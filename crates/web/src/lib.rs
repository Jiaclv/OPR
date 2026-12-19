//! HTTP surface compatible with OpenProject API v3 (HAL+JSON).

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Form, Path, Query, RawQuery, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use base64::Engine;
use oprs_application::{
    extract_cookie, ActionView, AuthService, CapabilitySelect, CapabilityView, CategoryView,
    DayRecord, FilterInstanceSchemasView, FormattedText, GroupView, HelpTextView, LabelView,
    ListQueryParams, LoginOutcome, MeetingAgendaItemView, MeetingOccurrenceView,
    MeetingOutcomeView, MeetingSectionView, MeetingView, MembershipView, NewsView,
    OAuthApplicationView, PhaseDefinitionView, PlaceholderUserView, PriorityView,
    ProjectDetailView, ProjectListView, ProjectPhaseView, ProjectVersionQueryParams,
    QueryColumnView, QueryDefaultView, QueryDetailView, RecurringMeetingView, RelationDetailView,
    RelationView, RoleView, RootView, SchemaProfile, SchemaTypeKind, SessionAuthOutcome,
    StatusService, TimeEntriesActivityView, TokenAuthOutcome, TypeView, UserNonWorkingTimeRecord,
    UserNonWorkingTimesView, UserView, UserWorkingHoursRecord, UserWorkingHoursView,
    ValueSchemaView, VersionView, WikiPageView, WorkPackageCollectionParams,
    WorkPackageCollectionView, WorkPackageSchemaView, WorkPackageSumsView, WorkPackageView,
};
use oprs_domain::{ApiError, ApiErrorKind, StatusView, UserRecord};
use oprs_store::PgStatusRepository;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

mod filter_schema_bodies;
mod grid_bodies;
mod schema_bodies;
mod work_package_select;
mod wp_schema_bodies;

pub const HAL_CONTENT_TYPE: &str = "application/hal+json; charset=utf-8";
pub const SUCCESS_CACHE_CONTROL: &str = "max-age=0, private, must-revalidate";
pub const ERROR_CACHE_CONTROL: &str = "no-cache";
const VARY_VALUE: &str = "Accept-Encoding, Origin";
const SERVICE_DESC_LINK: &str = "</api/v3/openapi.json>; rel=\"service-desc\"";
const OPENAPI_V3_JSON: &str = include_str!("../assets/openapi_v3.json");
const OPENAPI_V3_YAML: &str = include_str!("../assets/openapi_v3.yml");
const OPENAPI_FIXTURE_URL: &str = "http://localhost:18081/";
const SESSION_CSRF_COOKIE: &str = "_open_project_session_csrf";
const BASELINE_CSP: &str = "default-src 'self' https://*.chargebee.com https://openproject-docs.s3.eu-central-1.amazonaws.com; base-uri 'self'; font-src 'self' https://*.chargebee.com data:; form-action 'self' https://*.chargebee.com https://openproject-docs.s3.eu-central-1.amazonaws.com; frame-src https://releases.openproject.com/v1/check.svg https://*.chargebee.com 'self'; frame-ancestors 'self'; img-src 'self' * data: blob:; manifest-src 'self'; worker-src 'self'; script-src 'self' https://*.chargebee.com js.chargebee.com; script-src-attr 'none'; style-src 'self' https://*.chargebee.com 'unsafe-inline'; object-src https://releases.openproject.com/v1/check.svg; connect-src 'self' https://*.chargebee.com https://start.openproject.com; media-src 'self' https://*.chargebee.com https://openproject-docs.s3.eu-central-1.amazonaws.com";

#[derive(Debug, Clone)]
pub struct WebConfig {
    /// OpenProject relative URL root, normalized to "" or "/prefix" (no trailing slash).
    pub url_root: String,
    /// Value of the host header used to build absolute OAuth metadata URLs.
    pub host_name: String,
    pub https: bool,
    pub login_required: bool,
    /// Default interface language from OPENPROJECT_DEFAULT__LANGUAGE.
    pub default_language: String,
    /// T02-only harness identity header. Disabled by default.
    pub enable_test_identity: bool,
}

impl WebConfig {
    pub fn api_v3_root(&self) -> String {
        format!("{}/api/v3", self.url_root)
    }

    pub fn base_url(&self) -> String {
        format!(
            "{}://{}{}",
            if self.https { "https" } else { "http" },
            self.host_name,
            self.url_root
        )
    }

    pub fn normalize_url_root(raw: &str) -> String {
        let trimmed = raw.trim().trim_end_matches('/');
        if trimmed.is_empty() || trimmed == "/" {
            String::new()
        } else if trimmed.starts_with('/') {
            trimmed.to_string()
        } else {
            format!("/{trimmed}")
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    pub service: Arc<StatusService<PgStatusRepository>>,
    pub auth: Arc<AuthService<PgStatusRepository>>,
    pub config: Arc<WebConfig>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuthFailure {
    Basic,
    Bearer { description: Option<&'static str> },
}

enum ResolvedAuth {
    User(UserRecord),
    Missing,
    Invalid(AuthFailure),
    SessionExpired,
    SessionNotFound,
    Error,
}

#[derive(Debug, Serialize)]
struct HalLink {
    href: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    rel_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    method: Option<String>,
}

impl HalLink {
    fn new(href: impl Into<String>) -> Self {
        Self {
            href: href.into(),
            title: None,
            rel_type: None,
            method: None,
        }
    }
}

#[derive(Debug, Serialize)]
struct StatusLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
}

#[derive(Debug, Serialize)]
struct StatusHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    name: String,
    category: Option<String>,
    #[serde(rename = "isClosed")]
    is_closed: bool,
    color: Option<String>,
    #[serde(rename = "isDefault")]
    is_default: bool,
    #[serde(rename = "isReadonly")]
    is_readonly: Option<bool>,
    #[serde(rename = "excludedFromTotals")]
    excluded_from_totals: bool,
    #[serde(rename = "defaultDoneRatio")]
    default_done_ratio: i32,
    position: Option<i32>,
    #[serde(rename = "_links")]
    links: StatusLinks,
}

impl StatusHal {
    fn from_view(view: StatusView, api_root: &str) -> Self {
        let href = format!("{api_root}/statuses/{}", view.id);
        Self {
            type_: "Status",
            id: view.id,
            name: view.name.clone(),
            category: view.category,
            is_closed: view.is_closed,
            color: view.color,
            is_default: view.is_default,
            is_readonly: view.is_readonly,
            excluded_from_totals: view.excluded_from_totals,
            default_done_ratio: view.default_done_ratio,
            position: view.position,
            links: StatusLinks {
                self_link: HalLink {
                    href,
                    title: Some(view.name),
                    rel_type: None,
                    method: None,
                },
            },
        }
    }
}

#[derive(Debug, Serialize)]
struct EmbeddedStatuses {
    elements: Vec<StatusHal>,
}

#[derive(Debug, Serialize)]
struct CollectionLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
}

#[derive(Debug, Serialize)]
struct StatusCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: usize,
    count: usize,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedStatuses,
    #[serde(rename = "_links")]
    links: CollectionLinks,
}

#[derive(Debug, Serialize)]
struct RootLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    configuration: HalLink,
    #[serde(skip_serializing_if = "Option::is_none")]
    memberships: Option<HalLink>,
    priorities: HalLink,
    relations: HalLink,
    statuses: HalLink,
    time_entries: HalLink,
    types: HalLink,
    #[serde(skip_serializing_if = "Option::is_none")]
    user: Option<HalLink>,
    #[serde(rename = "userPreferences")]
    user_preferences: HalLink,
    #[serde(rename = "workPackages")]
    work_packages: HalLink,
}

#[derive(Debug, Serialize)]
struct RootHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    #[serde(rename = "instanceName")]
    instance_name: String,
    #[serde(rename = "coreVersion", skip_serializing_if = "Option::is_none")]
    core_version: Option<String>,
    #[serde(rename = "_links")]
    links: RootLinks,
}

#[derive(Debug, Serialize)]
struct UserLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    #[serde(skip_serializing_if = "Option::is_none")]
    memberships: Option<HalLink>,
    #[serde(rename = "showUser", skip_serializing_if = "Option::is_none")]
    show_user: Option<HalLink>,
    #[serde(rename = "updateImmediately", skip_serializing_if = "Option::is_none")]
    update_immediately: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lock: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unlock: Option<HalLink>,
}

#[derive(Debug, Serialize)]
struct UserHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    name: String,
    #[serde(rename = "createdAt", skip_serializing_if = "Option::is_none")]
    created_at: Option<String>,
    #[serde(rename = "updatedAt", skip_serializing_if = "Option::is_none")]
    updated_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    login: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    admin: Option<bool>,
    #[serde(rename = "firstName", skip_serializing_if = "Option::is_none")]
    first_name: Option<String>,
    #[serde(rename = "lastName", skip_serializing_if = "Option::is_none")]
    last_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    email: Option<String>,
    avatar: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<String>,
    #[serde(rename = "identityUrl", skip_serializing_if = "Option::is_none")]
    identity_url: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<String>,
    #[serde(rename = "_links")]
    links: UserLinks,
}

#[derive(Debug, Serialize)]
struct TypeHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    name: String,
    description: Option<String>,
    color: Option<String>,
    position: Option<i32>,
    #[serde(rename = "isDefault")]
    is_default: bool,
    #[serde(rename = "isMilestone")]
    is_milestone: bool,
    #[serde(rename = "createdAt")]
    created_at: Option<String>,
    #[serde(rename = "updatedAt")]
    updated_at: Option<String>,
    #[serde(rename = "_links")]
    links: StatusLinks,
}

#[derive(Debug, Serialize)]
struct EmbeddedTypes {
    elements: Vec<TypeHal>,
}

#[derive(Debug, Serialize)]
struct TypeCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: usize,
    count: usize,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedTypes,
    #[serde(rename = "_links")]
    links: CollectionLinks,
}

#[derive(Debug, Serialize)]
struct PriorityHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    name: String,
    position: Option<i32>,
    color: Option<String>,
    #[serde(rename = "isDefault")]
    is_default: bool,
    #[serde(rename = "isActive")]
    is_active: bool,
    #[serde(rename = "_links")]
    links: StatusLinks,
}

#[derive(Debug, Serialize)]
struct EmbeddedPriorities {
    elements: Vec<PriorityHal>,
}

#[derive(Debug, Serialize)]
struct PriorityCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: usize,
    count: usize,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedPriorities,
    #[serde(rename = "_links")]
    links: CollectionLinks,
}

fn type_hal(view: TypeView, api_root: &str) -> TypeHal {
    let href = format!("{api_root}/types/{}", view.id);
    TypeHal {
        type_: "Type",
        id: view.id,
        name: view.name.clone(),
        description: view.description,
        color: view.color,
        position: view.position,
        is_default: view.is_default,
        is_milestone: view.is_milestone,
        created_at: view.created_at,
        updated_at: view.updated_at,
        links: StatusLinks {
            self_link: HalLink {
                href,
                title: Some(view.name),
                rel_type: None,
                method: None,
            },
        },
    }
}

fn priority_hal(view: PriorityView, api_root: &str) -> PriorityHal {
    let href = format!("{api_root}/priorities/{}", view.id);
    PriorityHal {
        type_: "Priority",
        id: view.id,
        name: view.name.clone(),
        position: view.position,
        color: view.color,
        is_default: view.is_default,
        is_active: view.is_active,
        links: StatusLinks {
            self_link: HalLink {
                href,
                title: Some(view.name),
                rel_type: None,
                method: None,
            },
        },
    }
}

#[derive(Debug, Serialize)]
struct FormattedTextHal {
    format: &'static str,
    raw: String,
    html: String,
}

#[derive(Debug, Serialize)]
struct ProjectStatusHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: String,
    name: String,
    #[serde(rename = "_links")]
    links: StatusLinks,
}

#[derive(Debug, Serialize)]
struct EmbeddedProjectStatus {
    status: ProjectStatusHal,
}

#[derive(Debug, Serialize)]
struct MethodFirstLink {
    method: String,
    href: String,
}

#[derive(Debug, Serialize)]
struct NullableLink {
    href: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
}

#[derive(Debug, Serialize)]
struct ProjectLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    #[serde(rename = "createWorkPackage", skip_serializing_if = "Option::is_none")]
    create_work_package: Option<HalLink>,
    #[serde(
        rename = "createWorkPackageImmediately",
        skip_serializing_if = "Option::is_none"
    )]
    create_work_package_immediately: Option<HalLink>,
    #[serde(rename = "workPackages", skip_serializing_if = "Option::is_none")]
    work_packages: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    storages: Option<Vec<HalLink>>,
    categories: HalLink,
    #[serde(skip_serializing_if = "Option::is_none")]
    versions: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    memberships: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    types: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    update: Option<HalLink>,
    #[serde(rename = "updateImmediately", skip_serializing_if = "Option::is_none")]
    update_immediately: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    delete: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    favor: Option<MethodFirstLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    disfavor: Option<MethodFirstLink>,
    schema: HalLink,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<NullableLink>,
    ancestors: Vec<HalLink>,
    #[serde(rename = "projectStorages")]
    project_storages: HalLink,
    parent: NullableLink,
}

#[derive(Debug, Serialize)]
struct ProjectHal {
    favorited: bool,
    #[serde(rename = "_embedded", skip_serializing_if = "Option::is_none")]
    embedded: Option<EmbeddedProjectStatus>,
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    identifier: Option<String>,
    name: Option<String>,
    active: bool,
    public: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<FormattedTextHal>,
    #[serde(rename = "createdAt")]
    created_at: Option<String>,
    #[serde(rename = "updatedAt")]
    updated_at: Option<String>,
    #[serde(rename = "statusExplanation", skip_serializing_if = "Option::is_none")]
    status_explanation: Option<FormattedTextHal>,
    #[serde(rename = "_links")]
    links: ProjectLinks,
}

fn project_hal(view: ProjectDetailView, api_root: &str) -> ProjectHal {
    project_hal_inner(view, api_root, true)
}

fn project_hal_inner(view: ProjectDetailView, api_root: &str, embed_status: bool) -> ProjectHal {
    let id = view.id;
    let project_href = format!("{api_root}/projects/{id}");
    let workspaces = format!("{api_root}/workspaces/{id}");
    let method_link = |href: String, method: &str| HalLink {
        href,
        title: None,
        rel_type: None,
        method: Some(method.to_string()),
    };
    let embedded = if !embed_status {
        None
    } else {
        view.status.as_ref().map(|status| EmbeddedProjectStatus {
            status: ProjectStatusHal {
                type_: "ProjectStatus",
                id: status.code.clone(),
                name: status.name.clone(),
                links: StatusLinks {
                    self_link: HalLink {
                        href: format!("{api_root}/project_statuses/{}", status.code),
                        title: Some(status.name.clone()),
                        rel_type: None,
                        method: None,
                    },
                },
            },
        })
    };
    let description = view.description.as_ref().map(|text| FormattedTextHal {
        format: "markdown",
        raw: text.raw.clone(),
        html: text.html.clone(),
    });
    let status_explanation = view
        .status_explanation
        .as_ref()
        .map(|text| FormattedTextHal {
            format: "markdown",
            raw: text.raw.clone(),
            html: text.html.clone(),
        });
    let links = ProjectLinks {
        self_link: HalLink {
            href: project_href.clone(),
            title: view.name.clone(),
            rel_type: None,
            method: None,
        },
        create_work_package: view.can_add_work_packages.then(|| {
            method_link(format!("{workspaces}/work_packages/form"), "post")
        }),
        create_work_package_immediately: view.can_add_work_packages.then(|| {
            method_link(format!("{workspaces}/work_packages"), "post")
        }),
        work_packages: view
            .can_view_work_packages
            .then(|| HalLink::new(format!("{workspaces}/work_packages"))),
        storages: view.can_view_file_links.then(Vec::new),
        categories: HalLink::new(format!("{workspaces}/categories")),
        versions: (view.can_view_work_packages || view.can_manage_versions)
            .then(|| HalLink::new(format!("{workspaces}/versions"))),
        memberships: view.can_view_members.then(|| {
            HalLink::new(format!(
                "{api_root}/memberships?filters=%5B%7B%22project%22%3A%7B%22operator%22%3A%22%3D%22%2C%22values%22%3A%5B%22{id}%22%5D%7D%7D%5D"
            ))
        }),
        types: (view.can_view_work_packages || view.can_manage_types)
            .then(|| HalLink::new(format!("{workspaces}/types"))),
        update: view
            .can_edit_project
            .then(|| method_link(format!("{project_href}/form"), "post")),
        update_immediately: view
            .can_edit_project
            .then(|| method_link(project_href.clone(), "patch")),
        delete: view
            .is_admin
            .then(|| method_link(project_href.clone(), "delete")),
        favor: (view.is_logged_in && !view.favorited).then(|| MethodFirstLink {
            method: "post".to_string(),
            href: format!("{workspaces}/favorite"),
        }),
        disfavor: (view.is_logged_in && view.favorited).then(|| MethodFirstLink {
            method: "delete".to_string(),
            href: format!("{workspaces}/favorite"),
        }),
        schema: HalLink::new(format!("{api_root}/workspaces/schema")),
        status: view.can_view_project.then(|| NullableLink {
            href: view
                .status
                .as_ref()
                .map(|status| format!("{api_root}/project_statuses/{}", status.code)),
            title: view.status.as_ref().map(|status| status.name.clone()),
        }),
        ancestors: Vec::new(),
        project_storages: HalLink::new(format!(
            "{api_root}/project_storages?filters=%5B%7B%22projectId%22%3A%7B%22operator%22%3A%22%3D%22%2C%22values%22%3A%5B%22{id}%22%5D%7D%7D%5D"
        )),
        parent: NullableLink {
            href: None,
            title: None,
        },
    };
    ProjectHal {
        favorited: view.favorited,
        embedded,
        type_: "Project",
        id,
        identifier: view.identifier,
        name: view.name,
        active: view.active,
        public: view.public,
        description,
        created_at: view.created_at,
        updated_at: view.updated_at,
        status_explanation,
        links,
    }
}

#[derive(Debug, Serialize)]
struct TemplatedLink {
    href: String,
    templated: bool,
}

#[derive(Debug, Serialize)]
struct RepresentationLink {
    href: String,
    identifier: &'static str,
    #[serde(rename = "type")]
    rel_type: &'static str,
    title: &'static str,
}

#[derive(Debug, Serialize)]
struct OffsetCollectionLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    #[serde(rename = "jumpTo")]
    jump_to: TemplatedLink,
    #[serde(rename = "changeSize")]
    change_size: TemplatedLink,
    #[serde(rename = "previousByOffset", skip_serializing_if = "Option::is_none")]
    previous: Option<HalLink>,
    #[serde(rename = "nextByOffset", skip_serializing_if = "Option::is_none")]
    next: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    representations: Option<Vec<RepresentationLink>>,
}

#[derive(Debug, Serialize)]
struct EmbeddedUsers {
    elements: Vec<UserHal>,
}

#[derive(Debug, Serialize)]
struct AttachmentCollectionElements {
    elements: Vec<serde_json::Value>,
}

#[derive(Debug, Serialize)]
struct WorkPackageAttachmentCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "_embedded")]
    embedded: AttachmentCollectionElements,
    #[serde(rename = "_links")]
    links: CollectionLinks,
}

#[derive(Debug, Serialize)]
struct UnpaginatedUserCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedUsers,
    #[serde(rename = "_links")]
    links: CollectionLinks,
}

#[derive(Debug, Serialize)]
struct UserCollectionPageHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "pageSize")]
    page_size: i64,
    offset: i64,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedUsers,
    #[serde(rename = "_links")]
    links: OffsetCollectionLinks,
}

#[derive(Debug, Serialize)]
struct EmbeddedProjects {
    elements: Vec<ProjectHal>,
}

#[derive(Debug, Serialize)]
struct QueryAvailableProjectsLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    #[serde(rename = "jumpTo")]
    jump_to: TemplatedLink,
    #[serde(rename = "changeSize")]
    change_size: TemplatedLink,
    representations: Vec<RepresentationLink>,
}

#[derive(Debug, Serialize)]
struct QueryAvailableProjectsHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "pageSize")]
    page_size: i64,
    offset: i64,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedProjects,
    #[serde(rename = "_links")]
    links: QueryAvailableProjectsLinks,
}

#[derive(Debug, Serialize)]
struct ProjectCollectionPageHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "pageSize")]
    page_size: i64,
    offset: i64,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedProjects,
    #[serde(rename = "_links")]
    links: OffsetCollectionLinks,
}

fn encode_query_component(raw: &str) -> String {
    let mut out = String::new();
    for byte in raw.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn percent_decode_form(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                if let (Some(high), Some(low)) =
                    (hex_nibble(bytes[index + 1]), hex_nibble(bytes[index + 2]))
                {
                    out.push((high << 4) | low);
                    index += 3;
                } else {
                    out.push(b'%');
                    index += 1;
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query_detail_self_props(raw: Option<&str>) -> String {
    let mut entries: Vec<(usize, String, String)> = Vec::new();
    for (index, pair) in raw
        .unwrap_or("")
        .split('&')
        .filter(|part| !part.is_empty())
        .enumerate()
    {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = percent_decode_form(key);
        if key == "valid_subset" {
            continue;
        }
        entries.push((index, key, percent_decode_form(value)));
    }
    entries.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)));
    entries
        .into_iter()
        .map(|(_, key, value)| {
            format!(
                "{}={}",
                encode_query_component(&key),
                encode_query_component(&value)
            )
        })
        .collect::<Vec<_>>()
        .join("&")
}

fn raw_json_value(raw: &str) -> Box<serde_json::value::RawValue> {
    serde_json::value::RawValue::from_string(raw.to_string()).unwrap_or_else(|_| {
        serde_json::value::RawValue::from_string("{}".to_string())
            .expect("static empty JSON object")
    })
}

fn query_props_value(props: &str, wanted: &str) -> Option<String> {
    props.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        if percent_decode_form(key) == wanted {
            Some(percent_decode_form(value))
        } else {
            None
        }
    })
}

enum CollectionColumnParams {
    Parsed {
        columns: Option<Vec<String>>,
        highlighted: Option<Vec<String>>,
    },
    PlainColumns,
    BadQuery,
}

fn collection_query_bad_request_response() -> Response {
    Response::builder()
        .status(StatusCode::BAD_REQUEST)
        .header(header::CONTENT_TYPE, "text/html; charset=UTF-8")
        .header(header::VARY, "Origin")
        .header("x-content-type-options", "nosniff")
        .header("x-frame-options", "SAMEORIGIN")
        .body(Body::empty())
        .unwrap_or_else(|_| Response::new(Body::empty()))
}

enum RackColumnParam {
    Array(Vec<String>),
    Scalar(String),
}

fn parse_collection_column_params(raw: Option<&str>) -> CollectionColumnParams {
    let mut states: HashMap<&'static str, RackColumnParam> = HashMap::new();
    for pair in raw.unwrap_or("").split('&').filter(|part| !part.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = percent_decode_form(key);
        let value = percent_decode_form(value);
        let (base, bracketed) = match key.as_str() {
            "columns" => ("columns", false),
            "columns[]" => ("columns", true),
            "c" => ("c", false),
            "c[]" => ("c", true),
            "column_names" => ("column_names", false),
            "column_names[]" => ("column_names", true),
            "highlightedAttributes" => ("highlightedAttributes", false),
            "highlightedAttributes[]" => ("highlightedAttributes", true),
            _ => continue,
        };
        if bracketed {
            match states.get_mut(base) {
                Some(RackColumnParam::Scalar(_)) => return CollectionColumnParams::BadQuery,
                Some(RackColumnParam::Array(values)) => values.push(value),
                None => {
                    states.insert(base, RackColumnParam::Array(vec![value]));
                }
            }
        } else {
            states.insert(base, RackColumnParam::Scalar(value));
        }
    }
    let mut columns = None;
    for base in ["columns", "c", "column_names"] {
        if let Some(state) = states.get(base) {
            match state {
                RackColumnParam::Scalar(_) => return CollectionColumnParams::PlainColumns,
                RackColumnParam::Array(values) => {
                    columns = Some(values.clone());
                }
            }
            break;
        }
    }
    let highlighted = match states.get("highlightedAttributes") {
        None => None,
        Some(RackColumnParam::Scalar(value)) => {
            if value.trim().is_empty() {
                None
            } else {
                Some(vec![value.clone()])
            }
        }
        Some(RackColumnParam::Array(values)) => Some(values.clone()),
    };
    CollectionColumnParams::Parsed {
        columns,
        highlighted,
    }
}

fn collection_query(
    filters_json: &str,
    offset: &str,
    page_size: &str,
    sort_json: Option<&str>,
) -> String {
    let mut query = format!(
        "filters={}&offset={}&pageSize={}",
        encode_query_component(filters_json),
        encode_query_component(offset),
        encode_query_component(page_size)
    );
    if let Some(sort_json) = sort_json {
        query.push_str("&sortBy=");
        query.push_str(&encode_query_component(sort_json));
    }
    query
}

fn collection_links(
    base_path: &str,
    filters_json: &str,
    page: i64,
    page_size: i64,
    total: i64,
    sort_json: Option<&str>,
    representations_base: Option<&str>,
) -> OffsetCollectionLinks {
    let page_size_str = page_size.to_string();
    let page_str = page.to_string();
    let make = |offset_str: &str, size_str: &str| -> String {
        format!(
            "{base_path}?{}",
            collection_query(filters_json, offset_str, size_str, sort_json)
        )
    };
    let self_link = HalLink::new(make(&page_str, &page_size_str));
    let jump_to = TemplatedLink {
        href: make("{offset}", &page_size_str),
        templated: true,
    };
    let change_size = TemplatedLink {
        href: make(&page_str, "{size}"),
        templated: true,
    };
    let previous = (page > 1).then(|| HalLink::new(make(&(page - 1).to_string(), &page_size_str)));
    let next = (page.saturating_mul(page_size) < total)
        .then(|| HalLink::new(make(&(page + 1).to_string(), &page_size_str)));
    let representations = representations_base.map(|base| {
        let query = collection_query(filters_json, &page_str, &page_size_str, sort_json);
        vec![
            RepresentationLink {
                href: format!("{base}.csv?{query}"),
                identifier: "csv",
                rel_type: "text/csv",
                title: "CSV",
            },
            RepresentationLink {
                href: format!("{base}.xls?{query}"),
                identifier: "xls",
                rel_type: "application/vnd.ms-excel",
                title: "XLS",
            },
        ]
    });
    OffsetCollectionLinks {
        self_link,
        jump_to,
        change_size,
        previous,
        next,
        representations,
    }
}

fn collection_links_without_filters(
    base_path: &str,
    page: i64,
    page_size: i64,
    total: i64,
) -> OffsetCollectionLinks {
    let page_size_str = page_size.to_string();
    let page_str = page.to_string();
    let make = |offset_str: &str, size_str: &str| -> String {
        format!(
            "{base_path}?offset={}&pageSize={}",
            encode_query_component(offset_str),
            encode_query_component(size_str)
        )
    };
    let self_link = HalLink::new(make(&page_str, &page_size_str));
    let jump_to = TemplatedLink {
        href: make("{offset}", &page_size_str),
        templated: true,
    };
    let change_size = TemplatedLink {
        href: make(&page_str, "{size}"),
        templated: true,
    };
    let previous = (page > 1).then(|| HalLink::new(make(&(page - 1).to_string(), &page_size_str)));
    let next = (page.saturating_mul(page_size) < total)
        .then(|| HalLink::new(make(&(page + 1).to_string(), &page_size_str)));
    OffsetCollectionLinks {
        self_link,
        jump_to,
        change_size,
        previous,
        next,
        representations: None,
    }
}

#[derive(Debug, Default, Deserialize)]
struct ListQueryRaw {
    offset: Option<String>,
    #[serde(rename = "pageSize")]
    page_size: Option<String>,
    filters: Option<String>,
    #[serde(rename = "sortBy")]
    sort_by: Option<String>,
    #[serde(rename = "groupBy")]
    group_by: Option<String>,
}

impl ListQueryRaw {
    fn into_params(self) -> ListQueryParams {
        ListQueryParams {
            offset: self.offset,
            page_size: self.page_size,
            filters: self.filters,
            sort_by: self.sort_by,
            group_by: self.group_by,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct CapabilityListQueryRaw {
    offset: Option<String>,
    #[serde(rename = "pageSize")]
    page_size: Option<String>,
    filters: Option<String>,
    #[serde(rename = "sortBy")]
    sort_by: Option<String>,
    select: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct WorkPackageCollectionQueryRaw {
    offset: Option<String>,
    #[serde(rename = "pageSize")]
    page_size: Option<String>,
    filters: Option<String>,
    #[serde(rename = "sortBy")]
    sort_by: Option<String>,
    #[serde(rename = "groupBy", alias = "group_by", alias = "g")]
    group_by: Option<String>,
    #[serde(rename = "showSums")]
    show_sums: Option<String>,
    #[serde(rename = "showHierarchies")]
    show_hierarchies: Option<String>,
    #[serde(rename = "includeSubprojects")]
    include_subprojects: Option<String>,
    #[serde(rename = "timelineVisible")]
    timeline_visible: Option<String>,
    #[serde(rename = "timelineZoomLevel")]
    timeline_zoom_level: Option<String>,
    #[serde(rename = "highlightingMode")]
    highlighting_mode: Option<String>,
    #[serde(rename = "displayRepresentation")]
    display_representation: Option<String>,
    #[serde(rename = "timelineLabels")]
    timeline_labels: Option<String>,
    timestamps: Option<String>,
    #[serde(rename = "valid_subset")]
    valid_subset: Option<String>,
    query: Option<String>,
    #[serde(rename = "type")]
    relation_type: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct QueryDetailQueryRaw {
    offset: Option<String>,
    #[serde(rename = "pageSize")]
    page_size: Option<String>,
    filters: Option<String>,
    #[serde(rename = "sortBy")]
    sort_by: Option<String>,
    #[serde(rename = "showSums")]
    show_sums: Option<String>,
    #[serde(rename = "showHierarchies")]
    show_hierarchies: Option<String>,
    #[serde(rename = "includeSubprojects")]
    include_subprojects: Option<String>,
    #[serde(rename = "timelineVisible")]
    timeline_visible: Option<String>,
    #[serde(rename = "timelineZoomLevel")]
    timeline_zoom_level: Option<String>,
    #[serde(rename = "highlightingMode")]
    highlighting_mode: Option<String>,
    #[serde(rename = "displayRepresentation")]
    display_representation: Option<String>,
    #[serde(rename = "timelineLabels")]
    timeline_labels: Option<String>,
    timestamps: Option<String>,
    #[serde(rename = "groupBy", alias = "group_by", alias = "g")]
    group_by: Option<String>,
    #[serde(rename = "valid_subset")]
    valid_subset: Option<String>,
}

impl QueryDetailQueryRaw {
    fn into_params(
        self,
        columns: Option<Vec<String>>,
        highlighted_attributes: Option<Vec<String>>,
    ) -> oprs_application::QueryDetailParams {
        oprs_application::QueryDetailParams {
            filters: self.filters,
            sort_by: self.sort_by,
            offset: self.offset,
            page_size: self.page_size,
            columns,
            highlighted_attributes,
            show_sums: self.show_sums,
            show_hierarchies: self.show_hierarchies,
            include_subprojects: self.include_subprojects,
            timeline_visible: self.timeline_visible,
            timeline_zoom_level: self.timeline_zoom_level,
            timeline_labels: self.timeline_labels,
            timestamps: self.timestamps,
            display_representation: self.display_representation,
            highlighting_mode: self.highlighting_mode,
            group_by: self.group_by,
            valid_subset: self.valid_subset,
        }
    }
}

impl WorkPackageCollectionQueryRaw {
    fn into_params(self, default_page_size: i64) -> WorkPackageCollectionParams {
        WorkPackageCollectionParams {
            filters: self.filters,
            sort_by: self.sort_by,
            group_by: self.group_by,
            columns: None,
            highlighted_attributes: None,
            offset: self.offset,
            page_size: self.page_size,
            show_sums: self.show_sums,
            show_hierarchies: self.show_hierarchies,
            include_subprojects: self.include_subprojects,
            timeline_visible: self.timeline_visible,
            timeline_zoom_level: self.timeline_zoom_level,
            timeline_labels: self.timeline_labels,
            timestamps: self.timestamps,
            display_representation: self.display_representation,
            highlighting_mode: self.highlighting_mode,
            valid_subset: self.valid_subset,
            apply_valid_subset: false,
            typeahead: None,
            relatable_operator: None,
            relatable_wp_id: None,
            default_page_size,
        }
    }

    fn into_candidate_params(mut self, wp_id: i64) -> WorkPackageCollectionParams {
        let typeahead = self.query.take();
        let relation_type = self
            .relation_type
            .take()
            .unwrap_or_else(|| "relates".to_string());
        let mut params = self.into_params(10);
        params.typeahead = typeahead;
        params.relatable_operator = Some(relation_type);
        params.relatable_wp_id = Some(wp_id);
        params
    }
}

#[derive(Debug, Default, Deserialize)]
struct AvailableParentsQueryRaw {
    offset: Option<String>,
    #[serde(rename = "pageSize")]
    page_size: Option<String>,
    filters: Option<String>,
    #[serde(rename = "sortBy")]
    sort_by: Option<String>,
    of: Option<String>,
    #[serde(rename = "workspace_type")]
    workspace_type: Option<String>,
}

impl AvailableParentsQueryRaw {
    fn into_parts(self) -> (ListQueryParams, Option<String>, Option<String>) {
        (
            ListQueryParams {
                offset: self.offset,
                page_size: self.page_size,
                filters: self.filters,
                sort_by: self.sort_by,
                group_by: None,
            },
            self.of,
            self.workspace_type,
        )
    }
}

#[derive(Debug, Serialize)]
struct RoleHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    name: String,
    #[serde(rename = "_links")]
    links: StatusLinks,
}

#[derive(Debug, Serialize)]
struct EmbeddedRoles {
    elements: Vec<RoleHal>,
}

#[derive(Debug, Serialize)]
struct RoleCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedRoles,
    #[serde(rename = "_links")]
    links: CollectionLinks,
}

fn role_hal(view: RoleView, api_root: &str) -> RoleHal {
    let href = format!("{api_root}/roles/{}", view.id);
    RoleHal {
        type_: "Role",
        id: view.id,
        name: view.name.clone(),
        links: StatusLinks {
            self_link: HalLink {
                href,
                title: Some(view.name),
                rel_type: None,
                method: None,
            },
        },
    }
}

#[derive(Debug, Serialize)]
struct CategoryLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    project: HalLink,
    #[serde(rename = "defaultAssignee", skip_serializing_if = "Option::is_none")]
    default_assignee: Option<HalLink>,
}

#[derive(Debug, Serialize)]
struct CategoryHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    name: String,
    #[serde(rename = "_links")]
    links: CategoryLinks,
}

#[derive(Debug, Serialize)]
struct MeetingEmbeddedHal {
    attachments: WorkPackageAttachmentCollectionHal,
    author: UserHal,
    participants: Vec<UserHal>,
    project: ProjectHal,
}

#[derive(Debug, Serialize)]
struct MeetingLinksHal {
    attachments: HalLink,
    #[serde(rename = "addAttachment", skip_serializing_if = "Option::is_none")]
    add_attachment: Option<HalLink>,
    #[serde(rename = "self")]
    self_link: HalLink,
    schema: HalLink,
    #[serde(skip_serializing_if = "Option::is_none")]
    update: Option<HalLink>,
    #[serde(rename = "updateImmediately", skip_serializing_if = "Option::is_none")]
    update_immediately: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    delete: Option<HalLink>,
    #[serde(rename = "agendaItems")]
    agenda_items: HalLink,
    sections: HalLink,
    #[serde(rename = "recurringMeeting", skip_serializing_if = "Option::is_none")]
    recurring_meeting: Option<HalLink>,
    author: HalLink,
    participants: Vec<HalLink>,
    project: HalLink,
}

#[derive(Debug, Serialize)]
struct MeetingHal {
    #[serde(rename = "_embedded", skip_serializing_if = "Option::is_none")]
    embedded: Option<MeetingEmbeddedHal>,
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    location: Option<String>,
    #[serde(rename = "lockVersion")]
    lock_version: i32,
    #[serde(rename = "startTime")]
    start_time: String,
    #[serde(rename = "endTime")]
    end_time: String,
    duration: String,
    state: String,
    #[serde(rename = "agendaSortingMode")]
    agenda_sorting_mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    sharing: Option<String>,
    template: bool,
    notify: bool,
    #[serde(rename = "createdAt")]
    created_at: String,
    #[serde(rename = "updatedAt")]
    updated_at: String,
    #[serde(rename = "_links")]
    links: MeetingLinksHal,
}

#[derive(Debug, Serialize)]
struct EmbeddedMeetings {
    elements: Vec<MeetingHal>,
}

#[derive(Debug, Serialize)]
struct MeetingCollectionLinksHal {
    #[serde(rename = "self")]
    self_link: HalLink,
    #[serde(rename = "jumpTo")]
    jump_to: TemplatedLink,
    #[serde(rename = "changeSize")]
    change_size: TemplatedLink,
    #[serde(rename = "previousByOffset", skip_serializing_if = "Option::is_none")]
    previous: Option<HalLink>,
    #[serde(rename = "nextByOffset", skip_serializing_if = "Option::is_none")]
    next: Option<HalLink>,
    #[serde(
        rename = "createMeetingImmediately",
        skip_serializing_if = "Option::is_none"
    )]
    create_meeting_immediately: Option<HalLink>,
    #[serde(rename = "createMeeting", skip_serializing_if = "Option::is_none")]
    create_meeting: Option<HalLink>,
}

#[derive(Debug, Serialize)]
struct MeetingCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "pageSize")]
    page_size: i64,
    offset: i64,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedMeetings,
    #[serde(rename = "_links")]
    links: MeetingCollectionLinksHal,
}

#[derive(Debug, Serialize)]
struct MeetingSectionEmbeddedHal {
    meeting: MeetingHal,
}

#[derive(Debug, Serialize)]
struct MeetingSectionLinksHal {
    #[serde(rename = "self")]
    self_link: HalLink,
    meeting: HalLink,
}

#[derive(Debug, Serialize)]
struct MeetingSectionHal {
    #[serde(rename = "_embedded", skip_serializing_if = "Option::is_none")]
    embedded: Option<MeetingSectionEmbeddedHal>,
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    position: Option<i32>,
    backlog: bool,
    #[serde(rename = "createdAt")]
    created_at: String,
    #[serde(rename = "updatedAt")]
    updated_at: String,
    #[serde(rename = "_links")]
    links: MeetingSectionLinksHal,
}

fn meeting_section_hal(
    view: MeetingSectionView,
    api_root: &str,
    embed_meeting: bool,
) -> MeetingSectionHal {
    let MeetingSectionView {
        record,
        title,
        meeting,
    } = view;
    let id = record.id;
    let embedded = if embed_meeting {
        meeting.map(|meeting_view| MeetingSectionEmbeddedHal {
            meeting: meeting_hal(meeting_view, api_root, false),
        })
    } else {
        None
    };
    let links = MeetingSectionLinksHal {
        self_link: HalLink {
            href: format!("{api_root}/meeting_sections/{id}"),
            title: title.clone(),
            rel_type: None,
            method: None,
        },
        meeting: HalLink {
            href: format!("{api_root}/meetings/{}", record.meeting_id),
            title: Some(record.meeting_title.clone()),
            rel_type: None,
            method: None,
        },
    };
    MeetingSectionHal {
        embedded,
        type_: "MeetingSection",
        id,
        title,
        position: record.position,
        backlog: record.backlog,
        created_at: record.created_at,
        updated_at: record.updated_at,
        links,
    }
}

#[derive(Debug, Serialize)]
struct MeetingOutcomeLinksHal {
    #[serde(rename = "self")]
    self_link: HalLink,
    #[serde(skip_serializing_if = "Option::is_none")]
    author: Option<HalLink>,
    #[serde(rename = "agendaItem", skip_serializing_if = "Option::is_none")]
    agenda_item: Option<HalLink>,
    #[serde(rename = "workPackage", skip_serializing_if = "Option::is_none")]
    work_package: Option<HalLink>,
}

#[derive(Debug, Serialize)]
struct MeetingOutcomeEmbeddedHal {
    #[serde(skip_serializing_if = "Option::is_none")]
    author: Option<UserHal>,
    #[serde(rename = "workPackage", skip_serializing_if = "Option::is_none")]
    work_package: Option<WorkPackageHal>,
}

#[derive(Debug, Serialize)]
struct MeetingOutcomeHal {
    #[serde(rename = "_embedded", skip_serializing_if = "Option::is_none")]
    embedded: Option<MeetingOutcomeEmbeddedHal>,
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    notes: Option<FormattedTextHal>,
    #[serde(rename = "createdAt")]
    created_at: String,
    #[serde(rename = "updatedAt")]
    updated_at: String,
    #[serde(rename = "_links")]
    links: MeetingOutcomeLinksHal,
}

fn formatted_text_hal(text: FormattedText) -> FormattedTextHal {
    FormattedTextHal {
        format: "markdown",
        raw: text.raw,
        html: text.html,
    }
}

fn meeting_outcome_hal(view: MeetingOutcomeView, api_root: &str, embed: bool) -> MeetingOutcomeHal {
    let MeetingOutcomeView {
        record,
        kind,
        notes,
        author,
        agenda_item_title,
        work_package,
    } = view;
    let links = MeetingOutcomeLinksHal {
        self_link: HalLink {
            href: format!("{api_root}/meeting_outcomes/{}", record.id),
            title: Some(record.id.to_string()),
            rel_type: None,
            method: None,
        },
        author: author.as_ref().map(|author| HalLink {
            href: format!("{api_root}/users/{}", author.id),
            title: Some(author.name.clone()),
            rel_type: None,
            method: None,
        }),
        agenda_item: record.meeting_agenda_item_id.map(|id| HalLink {
            href: format!("{api_root}/meeting_agenda_items/{id}"),
            title: agenda_item_title.clone(),
            rel_type: None,
            method: None,
        }),
        work_package: work_package.as_ref().map(|work_package| HalLink {
            href: format!("{api_root}/work_packages/{}", work_package.record.id),
            title: Some(work_package.record.subject.clone()),
            rel_type: None,
            method: None,
        }),
    };
    let embedded = if embed && (author.is_some() || work_package.is_some()) {
        Some(MeetingOutcomeEmbeddedHal {
            author: author.map(|author| user_hal(author, api_root)),
            work_package: work_package
                .map(|work_package| work_package_hal(work_package, api_root, false)),
        })
    } else {
        None
    };
    MeetingOutcomeHal {
        embedded,
        type_: "MeetingOutcome",
        id: record.id,
        kind,
        notes: notes.map(formatted_text_hal),
        created_at: record.created_at,
        updated_at: record.updated_at,
        links,
    }
}

#[derive(Clone, Copy)]
struct AgendaItemEmbed {
    meeting: bool,
    author: bool,
    presenter: bool,
    work_package: bool,
    section: bool,
    outcomes: bool,
}

impl AgendaItemEmbed {
    const SECTION_OUTCOMES: Self = Self {
        meeting: false,
        author: false,
        presenter: false,
        work_package: false,
        section: true,
        outcomes: true,
    };
    const MEETING_SECTION_OUTCOMES: Self = Self {
        meeting: true,
        author: false,
        presenter: false,
        work_package: false,
        section: true,
        outcomes: true,
    };
    const SINGLE: Self = Self {
        meeting: true,
        author: true,
        presenter: true,
        work_package: true,
        section: true,
        outcomes: true,
    };
}

#[derive(Debug, Serialize)]
struct MeetingAgendaItemEmbeddedHal {
    #[serde(skip_serializing_if = "Option::is_none")]
    meeting: Option<MeetingHal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    author: Option<UserHal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    presenter: Option<UserHal>,
    #[serde(rename = "workPackage", skip_serializing_if = "Option::is_none")]
    work_package: Option<WorkPackageHal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    section: Option<MeetingSectionHal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    outcomes: Option<Vec<MeetingOutcomeHal>>,
}

#[derive(Debug, Serialize)]
struct MeetingAgendaItemLinksHal {
    #[serde(rename = "self")]
    self_link: HalLink,
    meeting: HalLink,
    #[serde(skip_serializing_if = "Option::is_none")]
    author: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    presenter: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    section: Option<HalLink>,
    outcomes: Vec<HalLink>,
    #[serde(rename = "workPackage", skip_serializing_if = "Option::is_none")]
    work_package: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    upvote: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    downvote: Option<HalLink>,
}

#[derive(Debug, Serialize)]
struct MeetingAgendaItemHal {
    #[serde(rename = "voteScore")]
    vote_score: i64,
    #[serde(rename = "_embedded", skip_serializing_if = "Option::is_none")]
    embedded: Option<MeetingAgendaItemEmbeddedHal>,
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    notes: Option<FormattedTextHal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    position: Option<i32>,
    #[serde(rename = "durationInMinutes", skip_serializing_if = "Option::is_none")]
    duration_in_minutes: Option<i32>,
    #[serde(rename = "itemType", skip_serializing_if = "Option::is_none")]
    item_type: Option<String>,
    #[serde(rename = "lockVersion")]
    lock_version: i32,
    #[serde(rename = "createdAt")]
    created_at: String,
    #[serde(rename = "updatedAt")]
    updated_at: String,
    #[serde(rename = "_links")]
    links: MeetingAgendaItemLinksHal,
}

fn meeting_agenda_item_hal(
    view: MeetingAgendaItemView,
    api_root: &str,
    embed: AgendaItemEmbed,
) -> MeetingAgendaItemHal {
    let MeetingAgendaItemView {
        record,
        notes,
        item_type,
        meeting,
        author,
        presenter,
        section,
        work_package,
        outcomes,
    } = view;
    let id = record.id;
    let in_backlog = section
        .as_ref()
        .map(|section| section.record.backlog)
        .unwrap_or(false);
    let votable = !in_backlog
        && meeting.record.agenda_sorting_mode == "vote_based"
        && !meeting.record.template
        && meeting.record.state != 4
        && meeting.record.state != 5;
    let method_link = |href: String| HalLink {
        href,
        title: None,
        rel_type: None,
        method: Some("post".to_string()),
    };
    let (upvote, downvote) = if votable {
        (
            Some(method_link(format!(
                "{api_root}/meeting_agenda_items/{id}/upvote"
            ))),
            Some(method_link(format!(
                "{api_root}/meeting_agenda_items/{id}/downvote"
            ))),
        )
    } else {
        (None, None)
    };
    let links = MeetingAgendaItemLinksHal {
        self_link: HalLink {
            href: format!("{api_root}/meeting_agenda_items/{id}"),
            title: record.title.clone(),
            rel_type: None,
            method: None,
        },
        meeting: HalLink {
            href: format!("{api_root}/meetings/{}", meeting.record.id),
            title: Some(meeting.record.title.clone()),
            rel_type: None,
            method: None,
        },
        author: author.as_ref().map(|author| HalLink {
            href: format!("{api_root}/users/{}", author.id),
            title: Some(author.name.clone()),
            rel_type: None,
            method: None,
        }),
        presenter: presenter.as_ref().map(|presenter| HalLink {
            href: format!("{api_root}/users/{}", presenter.id),
            title: Some(presenter.name.clone()),
            rel_type: None,
            method: None,
        }),
        section: section.as_ref().map(|section| HalLink {
            href: format!("{api_root}/meeting_sections/{}", section.record.id),
            title: section.title.clone(),
            rel_type: None,
            method: None,
        }),
        outcomes: outcomes
            .iter()
            .map(|outcome| HalLink {
                href: format!("{api_root}/meeting_outcomes/{}", outcome.record.id),
                title: Some(outcome.record.id.to_string()),
                rel_type: None,
                method: None,
            })
            .collect(),
        work_package: work_package.as_ref().map(|work_package| HalLink {
            href: format!("{api_root}/work_packages/{}", work_package.record.id),
            title: Some(work_package.record.subject.clone()),
            rel_type: None,
            method: None,
        }),
        upvote,
        downvote,
    };
    let has_embedded = embed.meeting
        || embed.author
        || embed.presenter
        || embed.work_package
        || embed.section
        || embed.outcomes;
    let embedded = if has_embedded {
        Some(MeetingAgendaItemEmbeddedHal {
            meeting: if embed.meeting {
                Some(meeting_hal(meeting.clone(), api_root, false))
            } else {
                None
            },
            author: if embed.author {
                author.clone().map(|author| user_hal(author, api_root))
            } else {
                None
            },
            presenter: if embed.presenter {
                presenter
                    .clone()
                    .map(|presenter| user_hal(presenter, api_root))
            } else {
                None
            },
            work_package: if embed.work_package {
                work_package
                    .clone()
                    .map(|work_package| work_package_hal(work_package, api_root, false))
            } else {
                None
            },
            section: if embed.section {
                section
                    .clone()
                    .map(|section| meeting_section_hal(section, api_root, false))
            } else {
                None
            },
            outcomes: if embed.outcomes {
                Some(
                    outcomes
                        .iter()
                        .cloned()
                        .map(|outcome| meeting_outcome_hal(outcome, api_root, false))
                        .collect(),
                )
            } else {
                None
            },
        })
    } else {
        None
    };
    MeetingAgendaItemHal {
        vote_score: record.vote_score,
        embedded,
        type_: "MeetingAgendaItem",
        id,
        title: record.title,
        notes: notes.map(formatted_text_hal),
        position: record.position,
        duration_in_minutes: record.duration_in_minutes,
        item_type,
        lock_version: record.lock_version,
        created_at: record.created_at,
        updated_at: record.updated_at,
        links,
    }
}

#[derive(Debug, Serialize)]
struct EmbeddedCollectionElements<T> {
    elements: Vec<T>,
}

#[derive(Debug, Serialize)]
struct UnpaginatedCollectionHal<T> {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: usize,
    count: usize,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedCollectionElements<T>,
    #[serde(rename = "_links")]
    links: CollectionLinks,
}

impl<T> UnpaginatedCollectionHal<T> {
    fn new(elements: Vec<T>, self_href: String) -> Self {
        let count = elements.len();
        Self {
            type_: "Collection",
            total: count,
            count,
            embedded: EmbeddedCollectionElements { elements },
            links: CollectionLinks {
                self_link: HalLink::new(self_href),
            },
        }
    }
}

#[derive(Debug, Serialize)]
struct GenericEmbeddedElements<T> {
    elements: Vec<T>,
}

#[derive(Debug, Serialize)]
struct PageCollectionHal<T> {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "pageSize")]
    page_size: i64,
    offset: i64,
    #[serde(rename = "_embedded")]
    embedded: GenericEmbeddedElements<T>,
    #[serde(rename = "_links")]
    links: OffsetCollectionLinks,
}

impl<T> PageCollectionHal<T> {
    fn empty(total: i64, page: i64, page_size: i64, links: OffsetCollectionLinks) -> Self {
        Self {
            type_: "Collection",
            total,
            count: 0,
            page_size,
            offset: page,
            embedded: GenericEmbeddedElements {
                elements: Vec::new(),
            },
            links,
        }
    }
}

#[derive(Debug, Serialize)]
struct RecurringMeetingEmbeddedHal {
    #[serde(skip_serializing_if = "Option::is_none")]
    author: Option<UserHal>,
    project: ProjectHal,
}

#[derive(Debug, Serialize)]
struct RecurringMeetingLinksHal {
    #[serde(rename = "self")]
    self_link: HalLink,
    #[serde(rename = "updateImmediately", skip_serializing_if = "Option::is_none")]
    update_immediately: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    delete: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    template: Option<HalLink>,
    #[serde(rename = "occurrencesUpcoming")]
    occurrences_upcoming: HalLink,
    #[serde(rename = "occurrencesPast")]
    occurrences_past: HalLink,
    #[serde(rename = "occurrencesCancelled")]
    occurrences_cancelled: HalLink,
    #[serde(rename = "occurrencesOpen")]
    occurrences_open: HalLink,
    #[serde(skip_serializing_if = "Option::is_none")]
    author: Option<HalLink>,
    project: HalLink,
}

#[derive(Debug, Serialize)]
struct RecurringMeetingHal {
    #[serde(rename = "_embedded", skip_serializing_if = "Option::is_none")]
    embedded: Option<RecurringMeetingEmbeddedHal>,
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    title: String,
    frequency: String,
    #[serde(rename = "monthlyDay", skip_serializing_if = "Option::is_none")]
    monthly_day: Option<i32>,
    #[serde(rename = "monthlyOrdinal", skip_serializing_if = "Option::is_none")]
    monthly_ordinal: Option<i32>,
    #[serde(rename = "monthlyWeekday", skip_serializing_if = "Option::is_none")]
    monthly_weekday: Option<String>,
    interval: i32,
    #[serde(rename = "endAfter")]
    end_after: String,
    #[serde(rename = "endDate")]
    end_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    iterations: Option<i32>,
    #[serde(rename = "timeZone")]
    time_zone: String,
    #[serde(rename = "startTime")]
    start_time: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    location: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    notify: Option<bool>,
    #[serde(rename = "createdAt")]
    created_at: String,
    #[serde(rename = "updatedAt")]
    updated_at: String,
    #[serde(rename = "_links")]
    links: RecurringMeetingLinksHal,
}

#[derive(Debug, Serialize)]
struct MeetingOccurrenceLinksHal {
    #[serde(rename = "self")]
    self_link: HalLink,
    #[serde(skip_serializing_if = "Option::is_none")]
    meeting: Option<HalLink>,
    #[serde(rename = "recurringMeeting")]
    recurring_meeting: HalLink,
}

#[derive(Debug, Serialize)]
struct MeetingOccurrenceHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    #[serde(rename = "startTime")]
    start_time: String,
    state: String,
    #[serde(rename = "_links")]
    links: MeetingOccurrenceLinksHal,
}

fn meeting_occurrence_hal(view: MeetingOccurrenceView, api_root: &str) -> MeetingOccurrenceHal {
    let MeetingOccurrenceView {
        start_time,
        state,
        meeting_id,
        recurring_meeting_id,
    } = view;
    let links = MeetingOccurrenceLinksHal {
        self_link: HalLink::new(format!(
            "{api_root}/recurring_meetings/{recurring_meeting_id}/occurrences/{start_time}"
        )),
        meeting: meeting_id
            .map(|meeting_id| HalLink::new(format!("{api_root}/meetings/{meeting_id}"))),
        recurring_meeting: HalLink::new(format!(
            "{api_root}/recurring_meetings/{recurring_meeting_id}"
        )),
    };
    MeetingOccurrenceHal {
        type_: "MeetingOccurrence",
        start_time,
        state,
        links,
    }
}

fn recurring_meeting_hal(
    view: RecurringMeetingView,
    api_root: &str,
    embed: bool,
) -> RecurringMeetingHal {
    let RecurringMeetingView {
        record,
        frequency,
        end_after,
        author,
        project,
        can_edit,
        can_delete,
    } = view;
    let id = record.id;
    let method_link = |href: String, method: &str| HalLink {
        href,
        title: None,
        rel_type: None,
        method: Some(method.to_string()),
    };
    let links = RecurringMeetingLinksHal {
        self_link: HalLink {
            href: format!("{api_root}/recurring_meetings/{id}"),
            title: Some(record.title.clone()),
            rel_type: None,
            method: None,
        },
        update_immediately: can_edit
            .then(|| method_link(format!("{api_root}/recurring_meetings/{id}"), "patch")),
        delete: can_delete
            .then(|| method_link(format!("{api_root}/recurring_meetings/{id}"), "delete")),
        template: record.template_id.map(|template_id| HalLink {
            href: format!("{api_root}/meetings/{template_id}"),
            title: record.template_title.clone(),
            rel_type: None,
            method: None,
        }),
        occurrences_upcoming: HalLink::new(format!(
            "{api_root}/recurring_meetings/{id}/occurrences/upcoming"
        )),
        occurrences_past: HalLink::new(format!(
            "{api_root}/recurring_meetings/{id}/occurrences/past"
        )),
        occurrences_cancelled: HalLink::new(format!(
            "{api_root}/recurring_meetings/{id}/occurrences/cancelled"
        )),
        occurrences_open: HalLink::new(format!(
            "{api_root}/recurring_meetings/{id}/occurrences/open"
        )),
        author: author.as_ref().map(|author| HalLink {
            href: format!("{api_root}/users/{}", author.id),
            title: Some(author.name.clone()),
            rel_type: None,
            method: None,
        }),
        project: HalLink {
            href: format!("{api_root}/projects/{}", project.id),
            title: project.name.clone(),
            rel_type: None,
            method: None,
        },
    };
    let embedded = if embed {
        Some(RecurringMeetingEmbeddedHal {
            author: author.map(|author| user_hal(author, api_root)),
            project: project_hal_inner(project, api_root, false),
        })
    } else {
        None
    };
    RecurringMeetingHal {
        embedded,
        type_: "RecurringMeeting",
        id,
        title: record.title,
        frequency,
        monthly_day: record.monthly_day,
        monthly_ordinal: record.monthly_ordinal,
        monthly_weekday: record.monthly_weekday,
        interval: record.interval,
        end_after,
        end_date: record.end_date,
        iterations: record.iterations,
        time_zone: record.time_zone,
        start_time: record.start_time,
        location: record.location,
        duration: record.duration,
        notify: record.notify,
        created_at: record.created_at,
        updated_at: record.updated_at,
        links,
    }
}

#[derive(Debug, Serialize)]
struct EmbeddedRecurringMeetings {
    elements: Vec<RecurringMeetingHal>,
}

#[derive(Debug, Serialize)]
struct RecurringMeetingCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "pageSize")]
    page_size: i64,
    offset: i64,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedRecurringMeetings,
    #[serde(rename = "_links")]
    links: OffsetCollectionLinks,
}

#[derive(Debug, Serialize)]
struct ActionLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
}

#[derive(Debug, Serialize)]
struct ActionHal {
    id: String,
    #[serde(rename = "_type")]
    type_: &'static str,
    #[serde(rename = "_links")]
    links: ActionLinks,
}

#[derive(Debug, Serialize)]
struct EmbeddedActions {
    elements: Vec<ActionHal>,
}

#[derive(Debug, Serialize)]
struct ActionCollectionLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    #[serde(rename = "jumpTo")]
    jump_to: TemplatedLink,
    #[serde(rename = "changeSize")]
    change_size: TemplatedLink,
    #[serde(rename = "nextByOffset", skip_serializing_if = "Option::is_none")]
    next: Option<HalLink>,
    #[serde(rename = "previousByOffset", skip_serializing_if = "Option::is_none")]
    previous: Option<HalLink>,
}

#[derive(Debug, Serialize)]
struct ActionCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    count: usize,
    total: i64,
    #[serde(rename = "_links")]
    links: ActionCollectionLinks,
    offset: i64,
    #[serde(rename = "pageSize")]
    page_size: i64,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedActions,
}

#[derive(Debug, Serialize)]
struct ShareLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    project: HalLink,
    entity: HalLink,
    principal: HalLink,
    roles: Vec<HalLink>,
}

#[derive(Debug, Serialize)]
struct ShareHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    #[serde(rename = "createdAt")]
    created_at: Option<String>,
    #[serde(rename = "updatedAt")]
    updated_at: Option<String>,
    #[serde(rename = "_links")]
    links: ShareLinks,
}

#[derive(Debug, Serialize)]
struct ShareDetailEmbeddedHal {
    project: ProjectHal,
    entity: WorkPackageHal,
    principal: UserHal,
    roles: Vec<RoleHal>,
}

#[derive(Debug, Serialize)]
struct ShareDetailHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    #[serde(rename = "createdAt")]
    created_at: Option<String>,
    #[serde(rename = "updatedAt")]
    updated_at: Option<String>,
    #[serde(rename = "_embedded")]
    embedded: ShareDetailEmbeddedHal,
    #[serde(rename = "_links")]
    links: ShareLinks,
}

#[derive(Debug, Serialize)]
struct EmbeddedShares {
    elements: Vec<ShareHal>,
}

#[derive(Debug, Serialize)]
struct ShareCollectionPageHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "pageSize")]
    page_size: i64,
    offset: i64,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedShares,
    #[serde(rename = "_links")]
    links: OffsetCollectionLinks,
}

#[derive(Debug, Serialize)]
struct WorkPackageReminderCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "pageSize")]
    page_size: i64,
    offset: i64,
    #[serde(rename = "_embedded")]
    embedded: EmptyEmbeddedElements,
    #[serde(rename = "_links")]
    links: OffsetCollectionLinks,
}

#[derive(Debug, Serialize)]
struct DayReasonLink {
    title: String,
    href: String,
}

#[derive(Debug, Serialize)]
struct DayLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    weekday: HalLink,
    #[serde(rename = "nonWorkingReasons", skip_serializing_if = "Option::is_none")]
    non_working_reasons: Option<Vec<DayReasonLink>>,
}

#[derive(Debug, Serialize)]
struct DayHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    date: String,
    name: String,
    working: bool,
    #[serde(rename = "_links")]
    links: DayLinks,
}

#[derive(Debug, Serialize)]
struct EmbeddedDays {
    elements: Vec<DayHal>,
}

#[derive(Debug, Serialize)]
struct DayCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: usize,
    count: usize,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedDays,
    #[serde(rename = "_links")]
    links: CollectionLinks,
}

fn day_name(day_of_week: i32) -> &'static str {
    match day_of_week {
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

fn day_hal(record: DayRecord, api_root: &str) -> DayHal {
    let name = day_name(record.day_of_week).to_string();
    let non_working_reasons = if record.working {
        None
    } else {
        let mut reasons = Vec::new();
        if !record.weekday_working {
            reasons.push(DayReasonLink {
                title: name.clone(),
                href: format!("{api_root}/days/week/{}", record.day_of_week),
            });
        }
        if let Some(non_working_name) = &record.non_working_name {
            reasons.push(DayReasonLink {
                title: non_working_name.clone(),
                href: format!("{api_root}/days/non_working/{}", record.date),
            });
        }
        Some(reasons)
    };
    DayHal {
        type_: "Day",
        date: record.date.clone(),
        name: name.clone(),
        working: record.working,
        links: DayLinks {
            self_link: HalLink {
                href: format!("{api_root}/days/{}", record.date),
                title: Some(name.clone()),
                rel_type: None,
                method: None,
            },
            weekday: HalLink {
                href: format!("{api_root}/days/week/{}", record.day_of_week),
                title: Some(name),
                rel_type: None,
                method: None,
            },
            non_working_reasons,
        },
    }
}

#[derive(Debug, Serialize)]
struct ValueSchemaPropertyHal {
    #[serde(rename = "type")]
    type_: String,
    name: String,
    required: bool,
    #[serde(rename = "hasDefault")]
    has_default: bool,
    writable: bool,
    options: serde_json::Value,
}

#[derive(Debug, Serialize)]
struct ValueSchemaLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
}

#[derive(Debug, Serialize)]
struct ValueSchemaHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    #[serde(rename = "_dependencies")]
    dependencies: Vec<serde_json::Value>,
    property: ValueSchemaPropertyHal,
    value: ValueSchemaPropertyHal,
    #[serde(rename = "_links")]
    links: ValueSchemaLinks,
}

fn value_schema_hal(view: ValueSchemaView, api_root: &str) -> ValueSchemaHal {
    let empty_options = || serde_json::json!({});
    let property = ValueSchemaPropertyHal {
        type_: "String".to_string(),
        name: "Property".to_string(),
        required: true,
        has_default: false,
        writable: false,
        options: empty_options(),
    };
    let value = ValueSchemaPropertyHal {
        type_: view.value_type,
        name: view.value_name,
        required: true,
        has_default: false,
        writable: false,
        options: empty_options(),
    };
    ValueSchemaHal {
        type_: "Schema",
        dependencies: Vec::new(),
        property,
        value,
        links: ValueSchemaLinks {
            self_link: HalLink::new(format!("{api_root}/values/schemas/{}", view.property)),
        },
    }
}

#[derive(Debug, Serialize)]
struct EmptyOffsetCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "pageSize")]
    page_size: i64,
    offset: i64,
    #[serde(rename = "_embedded")]
    embedded: EmptyEmbeddedElements,
    #[serde(rename = "_links")]
    links: OffsetCollectionLinks,
}

#[derive(Debug, Serialize)]
struct CapabilityContextLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
}

#[derive(Debug, Serialize)]
struct CapabilityContextHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: &'static str,
    #[serde(rename = "_links")]
    links: CapabilityContextLinks,
}

#[derive(Debug, Serialize)]
struct EmptyCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: usize,
    count: usize,
    #[serde(rename = "_embedded")]
    embedded: EmptyEmbeddedElements,
    #[serde(rename = "_links")]
    links: CollectionLinks,
}

#[derive(Debug, Serialize)]
struct UserWorkingHoursLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    user: HalLink,
}

#[derive(Debug, Serialize)]
struct UserWorkingHoursHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    #[serde(rename = "validFrom")]
    valid_from: String,
    #[serde(rename = "mondayHours")]
    monday_hours: f64,
    #[serde(rename = "tuesdayHours")]
    tuesday_hours: f64,
    #[serde(rename = "wednesdayHours")]
    wednesday_hours: f64,
    #[serde(rename = "thursdayHours")]
    thursday_hours: f64,
    #[serde(rename = "fridayHours")]
    friday_hours: f64,
    #[serde(rename = "saturdayHours")]
    saturday_hours: f64,
    #[serde(rename = "sundayHours")]
    sunday_hours: f64,
    #[serde(rename = "availabilityFactor")]
    availability_factor: i32,
    #[serde(rename = "_links")]
    links: UserWorkingHoursLinks,
}

#[derive(Debug, Serialize)]
struct EmbeddedUserWorkingHours {
    elements: Vec<UserWorkingHoursHal>,
}

#[derive(Debug, Serialize)]
struct UserWorkingHoursCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: usize,
    count: usize,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedUserWorkingHours,
    #[serde(rename = "_links")]
    links: CollectionLinks,
}

#[derive(Debug, Serialize)]
struct UserNonWorkingTimeLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    user: HalLink,
}

#[derive(Debug, Serialize)]
struct UserNonWorkingTimeHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    #[serde(rename = "startDate")]
    start_date: String,
    #[serde(rename = "endDate")]
    end_date: String,
    #[serde(rename = "_links")]
    links: UserNonWorkingTimeLinks,
}

#[derive(Debug, Serialize)]
struct EmbeddedUserNonWorkingTimes {
    elements: Vec<UserNonWorkingTimeHal>,
}

#[derive(Debug, Serialize)]
struct UserNonWorkingTimesCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: usize,
    count: usize,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedUserNonWorkingTimes,
    #[serde(rename = "_links")]
    links: CollectionLinks,
}

fn minutes_to_hours(minutes: i32) -> f64 {
    ((f64::from(minutes) / 60.0) * 100.0).round() / 100.0
}

fn user_working_hours_hal(
    record: UserWorkingHoursRecord,
    user_name: &str,
    api_root: &str,
) -> UserWorkingHoursHal {
    let user_link = |user_id: i64| HalLink {
        href: format!("{api_root}/users/{user_id}"),
        title: Some(user_name.to_string()),
        rel_type: None,
        method: None,
    };
    UserWorkingHoursHal {
        type_: "UserWorkingHours",
        id: record.id,
        valid_from: record.valid_from,
        monday_hours: minutes_to_hours(record.monday),
        tuesday_hours: minutes_to_hours(record.tuesday),
        wednesday_hours: minutes_to_hours(record.wednesday),
        thursday_hours: minutes_to_hours(record.thursday),
        friday_hours: minutes_to_hours(record.friday),
        saturday_hours: minutes_to_hours(record.saturday),
        sunday_hours: minutes_to_hours(record.sunday),
        availability_factor: record.availability_factor,
        links: UserWorkingHoursLinks {
            self_link: HalLink::new(format!(
                "{api_root}/users/{}/working_hours/{}",
                record.user_id, record.id
            )),
            user: user_link(record.user_id),
        },
    }
}

fn user_non_working_time_hal(
    record: UserNonWorkingTimeRecord,
    user_name: &str,
    api_root: &str,
) -> UserNonWorkingTimeHal {
    UserNonWorkingTimeHal {
        type_: "UserNonWorkingTime",
        id: record.id,
        start_date: record.start_date,
        end_date: record.end_date,
        links: UserNonWorkingTimeLinks {
            self_link: HalLink::new(format!(
                "{api_root}/users/{}/non_working_times/{}",
                record.user_id, record.id
            )),
            user: HalLink {
                href: format!("{api_root}/users/{}", record.user_id),
                title: Some(user_name.to_string()),
                rel_type: None,
                method: None,
            },
        },
    }
}

#[derive(Debug, Serialize)]
struct ViewProjectLink {
    href: Option<String>,
    title: Option<String>,
}

#[derive(Debug, Serialize)]
struct ViewLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    query: HalLink,
    project: ViewProjectLink,
}

#[derive(Debug, Serialize)]
struct ViewHal {
    #[serde(rename = "_type")]
    type_: String,
    id: i64,
    public: bool,
    starred: bool,
    name: String,
    #[serde(rename = "createdAt")]
    created_at: Option<String>,
    #[serde(rename = "updatedAt")]
    updated_at: Option<String>,
    #[serde(rename = "_links")]
    links: ViewLinks,
}

#[derive(Debug, Serialize)]
struct ViewDetailEmbeddedHal {
    query: QueryDetailHal,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<ProjectHal>,
}

#[derive(Debug, Serialize)]
struct ViewDetailHal {
    #[serde(rename = "_type")]
    type_: String,
    id: i64,
    public: bool,
    starred: bool,
    name: String,
    #[serde(rename = "createdAt")]
    created_at: Option<String>,
    #[serde(rename = "updatedAt")]
    updated_at: Option<String>,
    #[serde(rename = "_embedded")]
    embedded: ViewDetailEmbeddedHal,
    #[serde(rename = "_links")]
    links: ViewLinks,
}

#[derive(Debug, Serialize)]
struct EmbeddedViews {
    elements: Vec<ViewHal>,
}

#[derive(Debug, Serialize)]
struct ViewCollectionPageHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "pageSize")]
    page_size: i64,
    offset: i64,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedViews,
    #[serde(rename = "_links")]
    links: OffsetCollectionLinks,
}

fn view_type_name(raw: &str) -> String {
    let mut out = String::from("Views::");
    for part in raw.split('_') {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.extend(chars);
        }
    }
    out
}

#[derive(Debug, Serialize)]
struct QueryMetadataLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
}

#[derive(Debug, Serialize)]
struct QueryMetadataHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: String,
    name: String,
    #[serde(rename = "_links")]
    links: QueryMetadataLinks,
}

#[derive(Debug, Serialize)]
struct QueryRelationOfTypeColumnHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: String,
    name: String,
    #[serde(rename = "relationType")]
    relation_type: String,
    #[serde(rename = "_links")]
    links: QueryMetadataLinks,
}

#[derive(Debug, Serialize)]
struct QueryRelationToTypeColumnLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    #[serde(rename = "type")]
    type_link: HalLink,
}

#[derive(Debug, Serialize)]
struct QueryRelationToTypeColumnHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: String,
    name: String,
    #[serde(rename = "_links")]
    links: QueryRelationToTypeColumnLinks,
}

#[derive(Debug, Serialize)]
struct EmptyObject {}

#[derive(Debug, Serialize)]
struct SchemaPropertyHal {
    #[serde(rename = "type")]
    type_: &'static str,
    name: &'static str,
    required: bool,
    #[serde(rename = "hasDefault")]
    has_default: bool,
    writable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    location: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    options: Option<EmptyObject>,
    #[serde(rename = "_links", skip_serializing_if = "Option::is_none")]
    links: Option<EmptyObject>,
}

#[derive(Debug, Serialize)]
struct SchemaValuesWrapperHal {
    values: SchemaPropertyHal,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
enum SchemaDependencyValueHal {
    Empty(EmptyObject),
    Values(SchemaValuesWrapperHal),
}

#[derive(Debug, Serialize)]
struct SchemaDependencyHal<T> {
    #[serde(rename = "_type")]
    type_: &'static str,
    on: &'static str,
    dependencies: T,
}

#[derive(Debug, Serialize)]
struct TimeEntrySchemaHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    #[serde(rename = "_dependencies")]
    dependencies: Vec<EmptyObject>,
    id: SchemaPropertyHal,
    #[serde(rename = "createdAt")]
    created_at: SchemaPropertyHal,
    #[serde(rename = "updatedAt")]
    updated_at: SchemaPropertyHal,
    #[serde(rename = "spentOn")]
    spent_on: SchemaPropertyHal,
    #[serde(rename = "startTime")]
    start_time: SchemaPropertyHal,
    #[serde(rename = "endTime")]
    end_time: SchemaPropertyHal,
    hours: SchemaPropertyHal,
    comment: SchemaPropertyHal,
    ongoing: SchemaPropertyHal,
    user: SchemaPropertyHal,
    entity: SchemaPropertyHal,
    project: SchemaPropertyHal,
    activity: SchemaPropertyHal,
    #[serde(rename = "_links")]
    links: QueryMetadataLinks,
}

fn schema_property(
    type_: &'static str,
    name: &'static str,
    required: bool,
    has_default: bool,
    writable: bool,
    options: bool,
    links: bool,
) -> SchemaPropertyHal {
    SchemaPropertyHal {
        type_,
        name,
        required,
        has_default,
        writable,
        location: links.then_some("_links"),
        options: options.then_some(EmptyObject {}),
        links: links.then_some(EmptyObject {}),
    }
}

#[derive(Debug, Serialize)]
struct QueryFilterInstanceSchemaHal<T> {
    #[serde(rename = "_type")]
    type_: &'static str,
    #[serde(rename = "_dependencies")]
    dependencies: Vec<SchemaDependencyHal<T>>,
    name: SchemaPropertyHal,
    filter: SchemaPropertyHal,
    operator: SchemaPropertyHal,
    #[serde(rename = "_links")]
    links: QueryMetadataLinks,
}

#[derive(Debug, Serialize)]
struct StatusDepsHal {
    #[serde(rename = "/api/v3/queries/operators/o")]
    o: SchemaDependencyValueHal,
    #[serde(rename = "/api/v3/queries/operators/to_do")]
    to_do: SchemaDependencyValueHal,
    #[serde(rename = "/api/v3/queries/operators/in_progress")]
    in_progress: SchemaDependencyValueHal,
    #[serde(rename = "/api/v3/queries/operators/c")]
    c: SchemaDependencyValueHal,
    #[serde(rename = "/api/v3/queries/operators/%3D")]
    eq: SchemaDependencyValueHal,
    #[serde(rename = "/api/v3/queries/operators/%21")]
    not: SchemaDependencyValueHal,
    #[serde(rename = "/api/v3/queries/operators/%2A")]
    star: SchemaDependencyValueHal,
}

#[derive(Debug, Serialize)]
struct AssigneeDepsHal {
    #[serde(rename = "/api/v3/queries/operators/%3D")]
    eq: SchemaDependencyValueHal,
    #[serde(rename = "/api/v3/queries/operators/%21")]
    not: SchemaDependencyValueHal,
    #[serde(rename = "/api/v3/queries/operators/%2A")]
    star: SchemaDependencyValueHal,
    #[serde(rename = "/api/v3/queries/operators/%21%2A")]
    not_star: SchemaDependencyValueHal,
}

#[derive(Debug, Serialize)]
struct PriorityDepsHal {
    #[serde(rename = "/api/v3/queries/operators/%3D")]
    eq: SchemaDependencyValueHal,
    #[serde(rename = "/api/v3/queries/operators/%21")]
    not: SchemaDependencyValueHal,
}

fn schema_empty_dependency() -> SchemaDependencyValueHal {
    SchemaDependencyValueHal::Empty(EmptyObject {})
}

fn schema_values_dependency(type_name: &'static str) -> SchemaDependencyValueHal {
    SchemaDependencyValueHal::Values(SchemaValuesWrapperHal {
        values: SchemaPropertyHal {
            type_: type_name,
            name: "Values",
            required: true,
            has_default: false,
            writable: true,
            location: Some("_links"),
            options: None,
            links: Some(EmptyObject {}),
        },
    })
}

fn schema_name_property() -> SchemaPropertyHal {
    SchemaPropertyHal {
        type_: "String",
        name: "Name",
        required: true,
        has_default: true,
        writable: false,
        location: None,
        options: Some(EmptyObject {}),
        links: None,
    }
}

fn schema_filter_property() -> SchemaPropertyHal {
    SchemaPropertyHal {
        type_: "QueryFilter",
        name: "Filter",
        required: true,
        has_default: false,
        writable: true,
        location: Some("_links"),
        options: None,
        links: Some(EmptyObject {}),
    }
}

fn schema_operator_property() -> SchemaPropertyHal {
    SchemaPropertyHal {
        type_: "QueryOperator",
        name: "Operator",
        required: true,
        has_default: false,
        writable: true,
        location: Some("_links"),
        options: None,
        links: Some(EmptyObject {}),
    }
}

#[derive(Debug, Serialize)]
struct QueryFilterHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: String,
    #[serde(rename = "_links")]
    links: QueryMetadataLinks,
}

#[derive(Debug, Serialize)]
struct QuerySortByLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    column: HalLink,
    direction: HalLink,
}

#[derive(Debug, Serialize)]
struct QuerySortByHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: String,
    name: String,
    displayable: bool,
    #[serde(rename = "_links")]
    links: QuerySortByLinks,
}

#[derive(Debug, Serialize)]
struct QueryProjectLinkHal {
    href: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
}

#[derive(Debug, Serialize)]
struct MethodLinkHal {
    href: String,
    method: &'static str,
}

#[derive(Debug, Serialize)]
struct MethodTemplatedLinkHal {
    href: String,
    method: &'static str,
    templated: bool,
}

#[derive(Debug, Serialize)]
struct QueryGroupByLinkHal {
    href: Option<String>,
    title: Option<String>,
}

#[derive(Debug, Serialize)]
struct QueryFilterValueLinkHal {
    href: String,
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    templated: Option<bool>,
}

#[derive(Debug, Serialize)]
struct QueryFilterInstanceLinksHal {
    schema: HalLink,
    filter: HalLink,
    operator: HalLink,
    values: Vec<QueryFilterValueLinkHal>,
}

#[derive(Debug, Serialize)]
struct QueryFilterInstanceHal {
    #[serde(rename = "_type")]
    type_: String,
    name: String,
    #[serde(rename = "_links")]
    links: QueryFilterInstanceLinksHal,
}

#[derive(Debug, Serialize)]
struct QueryDetailLinksHal {
    #[serde(rename = "self")]
    self_link: HalLink,
    project: QueryProjectLinkHal,
    results: HalLink,
    #[serde(skip_serializing_if = "Option::is_none")]
    star: Option<MethodLinkHal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unstar: Option<MethodLinkHal>,
    schema: HalLink,
    update: MethodLinkHal,
    #[serde(rename = "updateImmediately")]
    update_immediately: MethodLinkHal,
    #[serde(rename = "updateOrderedWorkPackages")]
    update_ordered_work_packages: MethodLinkHal,
    delete: MethodLinkHal,
    #[serde(rename = "icalUrl", skip_serializing_if = "Option::is_none")]
    ical_url: Option<MethodLinkHal>,
    user: HalLink,
    #[serde(rename = "sortBy")]
    sort_by: Vec<HalLink>,
    #[serde(rename = "groupBy")]
    group_by: QueryGroupByLinkHal,
    columns: Vec<HalLink>,
    #[serde(rename = "highlightedAttributes")]
    highlighted_attributes: Vec<HalLink>,
}

#[derive(Debug, Serialize)]
struct QueryResultsLinksHal {
    #[serde(rename = "self")]
    self_link: HalLink,
    #[serde(rename = "jumpTo")]
    jump_to: TemplatedLink,
    #[serde(rename = "changeSize")]
    change_size: TemplatedLink,
    #[serde(rename = "previousByOffset", skip_serializing_if = "Option::is_none")]
    previous_by_offset: Option<HalLink>,
    #[serde(rename = "nextByOffset", skip_serializing_if = "Option::is_none")]
    next_by_offset: Option<HalLink>,
    #[serde(rename = "sumsSchema", skip_serializing_if = "Option::is_none")]
    sums_schema: Option<HalLink>,
    #[serde(rename = "editWorkPackage")]
    edit_work_package: MethodTemplatedLinkHal,
    #[serde(rename = "createWorkPackage")]
    create_work_package: MethodLinkHal,
    #[serde(rename = "createWorkPackageImmediate")]
    create_work_package_immediate: MethodLinkHal,
    #[serde(skip_serializing_if = "Option::is_none")]
    schemas: Option<HalLink>,
    representations: Vec<RepresentationLink>,
}

#[derive(Debug, Serialize)]
struct QueryGroupHal {
    value: Option<String>,
    count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    sums: Option<WorkPackageSumsHal>,
    #[serde(rename = "_links")]
    links: QueryGroupLinksHal,
}

#[derive(Debug, Serialize)]
struct QueryGroupLinksHal {
    #[serde(rename = "valueLink")]
    value_link: Vec<WorkPackageGroupValueLinkHal>,
    #[serde(rename = "groupBy")]
    group_by: QueryGroupByTitleHal,
}

#[derive(Debug, Serialize)]
struct QueryGroupByTitleHal {
    href: String,
    title: String,
}

#[derive(Debug, Serialize)]
struct QueryResultsEmbeddedHal {
    elements: Vec<WorkPackageHal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    schemas: Option<QuerySchemaCollectionHal>,
}

#[derive(Debug, Serialize)]
struct QuerySchemaCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: usize,
    count: usize,
    #[serde(rename = "_embedded")]
    embedded: QuerySchemaElementsHal,
    #[serde(rename = "_links")]
    links: QuerySchemaSelfLinksHal,
}

#[derive(Debug, Serialize)]
struct QuerySchemaElementsHal {
    elements: Vec<Box<serde_json::value::RawValue>>,
}

#[derive(Debug, Serialize)]
struct QuerySchemaSelfLinksHal {
    #[serde(rename = "self")]
    self_link: HalLink,
}

#[derive(Debug, Serialize)]
struct QueryResultsHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: usize,
    count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    groups: Option<Vec<QueryGroupHal>>,
    #[serde(rename = "pageSize")]
    page_size: i64,
    offset: i64,
    #[serde(rename = "totalSums", skip_serializing_if = "Option::is_none")]
    total_sums: Option<WorkPackageSumsHal>,
    #[serde(rename = "_embedded")]
    embedded: QueryResultsEmbeddedHal,
    #[serde(rename = "_links")]
    links: QueryResultsLinksHal,
}

#[derive(Debug, Serialize)]
struct QueryDetailEmbeddedHal {
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<ProjectHal>,
    user: UserHal,
    #[serde(rename = "sortBy")]
    sort_by: Vec<QuerySortByHal>,
    #[serde(rename = "groupBy", skip_serializing_if = "Option::is_none")]
    group_by: Option<QueryMetadataHal>,
    columns: Vec<QueryMetadataHal>,
    #[serde(rename = "highlightedAttributes")]
    highlighted_attributes: Vec<QueryMetadataHal>,
    results: QueryResultsHal,
}

#[derive(Debug, Serialize)]
struct WorkPackageCollectionLinksHal {
    #[serde(rename = "self")]
    self_link: HalLink,
    #[serde(rename = "jumpTo")]
    jump_to: TemplatedLink,
    #[serde(rename = "changeSize")]
    change_size: TemplatedLink,
    #[serde(rename = "previousByOffset", skip_serializing_if = "Option::is_none")]
    previous_by_offset: Option<HalLink>,
    #[serde(rename = "nextByOffset", skip_serializing_if = "Option::is_none")]
    next_by_offset: Option<HalLink>,
    #[serde(rename = "sumsSchema", skip_serializing_if = "Option::is_none")]
    sums_schema: Option<HalLink>,
    #[serde(rename = "editWorkPackage", skip_serializing_if = "Option::is_none")]
    edit_work_package: Option<MethodTemplatedLinkHal>,
    #[serde(rename = "createWorkPackage", skip_serializing_if = "Option::is_none")]
    create_work_package: Option<MethodLinkHal>,
    #[serde(
        rename = "createWorkPackageImmediate",
        skip_serializing_if = "Option::is_none"
    )]
    create_work_package_immediate: Option<MethodLinkHal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    schemas: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    representations: Option<Vec<RepresentationLink>>,
}

#[derive(Debug, Serialize)]
struct WorkPackageGroupValueLinkHal {
    href: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
}

#[derive(Debug, Serialize)]
struct WorkPackageGroupLinksHal {
    #[serde(rename = "valueLink")]
    value_link: Vec<WorkPackageGroupValueLinkHal>,
    #[serde(rename = "groupBy")]
    group_by: HalLink,
}

#[derive(Debug, Serialize)]
struct WorkPackageGroupHal {
    value: Option<String>,
    count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    sums: Option<WorkPackageSumsHal>,
    #[serde(rename = "_links")]
    links: WorkPackageGroupLinksHal,
}

#[derive(Debug, Serialize)]
struct WorkPackageSumsHal {
    #[serde(rename = "estimatedTime", skip_serializing_if = "Option::is_none")]
    estimated_time: Option<String>,
    #[serde(rename = "storyPoints")]
    story_points: Option<i64>,
    #[serde(rename = "percentageDone")]
    percentage_done: Option<i64>,
    #[serde(rename = "remainingTime")]
    remaining_time: Option<String>,
    #[serde(rename = "overallCosts", skip_serializing_if = "Option::is_none")]
    overall_costs: Option<String>,
    #[serde(rename = "laborCosts", skip_serializing_if = "Option::is_none")]
    labor_costs: Option<String>,
    #[serde(rename = "materialCosts", skip_serializing_if = "Option::is_none")]
    material_costs: Option<String>,
}

fn work_package_sums_hal(view: WorkPackageSumsView) -> WorkPackageSumsHal {
    let estimated_time = view
        .estimated_hours
        .and_then(|hours| format_iso_duration(Some(hours), 24));
    let remaining_time = view
        .remaining_hours
        .and_then(|hours| format_iso_duration(Some(hours), 24));
    WorkPackageSumsHal {
        estimated_time,
        story_points: view.story_points,
        percentage_done: view.percentage_done,
        remaining_time,
        overall_costs: view.include_costs.then_some(view.overall_costs),
        labor_costs: view.include_costs.then_some(view.labor_costs),
        material_costs: view.include_costs.then_some(view.material_costs),
    }
}

#[derive(Debug, Serialize)]
struct WorkPackageCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: usize,
    count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    groups: Option<Vec<WorkPackageGroupHal>>,
    #[serde(rename = "pageSize")]
    page_size: i64,
    offset: i64,
    #[serde(rename = "totalSums", skip_serializing_if = "Option::is_none")]
    total_sums: Option<WorkPackageSumsHal>,
    #[serde(rename = "_embedded")]
    embedded: QueryResultsEmbeddedHal,
    #[serde(rename = "_links")]
    links: WorkPackageCollectionLinksHal,
}

#[derive(Debug, Serialize)]
struct QueryDefaultLinksHal {
    #[serde(rename = "self")]
    self_link: HalLink,
    project: QueryProjectLinkHal,
    results: HalLink,
    schema: HalLink,
    update: MethodLinkHal,
    #[serde(rename = "updateImmediately", skip_serializing_if = "Option::is_none")]
    update_immediately: Option<MethodLinkHal>,
    #[serde(
        rename = "updateOrderedWorkPackages",
        skip_serializing_if = "Option::is_none"
    )]
    update_ordered_work_packages: Option<MethodLinkHal>,
    user: HalLink,
    #[serde(rename = "sortBy")]
    sort_by: Vec<HalLink>,
    #[serde(rename = "groupBy")]
    group_by: QueryGroupByLinkHal,
    columns: Vec<HalLink>,
    #[serde(rename = "highlightedAttributes")]
    highlighted_attributes: Vec<HalLink>,
}

#[derive(Debug, Serialize)]
struct QueryDefaultEmbeddedHal {
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<ProjectHal>,
    user: UserHal,
    #[serde(rename = "sortBy")]
    sort_by: Vec<QuerySortByHal>,
    #[serde(rename = "groupBy", skip_serializing_if = "Option::is_none")]
    group_by: Option<QueryMetadataHal>,
    columns: Vec<QueryMetadataHal>,
    #[serde(rename = "highlightedAttributes")]
    highlighted_attributes: Vec<QueryMetadataHal>,
    results: WorkPackageCollectionHal,
}

#[derive(Debug, Serialize)]
struct QueryDefaultHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    starred: bool,
    #[serde(rename = "createdAt")]
    created_at: Option<String>,
    #[serde(rename = "updatedAt")]
    updated_at: Option<String>,
    filters: Vec<QueryFilterInstanceHal>,
    #[serde(rename = "includeSubprojects")]
    include_subprojects: bool,
    sums: bool,
    public: bool,
    hidden: bool,
    #[serde(rename = "timelineVisible")]
    timeline_visible: bool,
    #[serde(rename = "showHierarchies")]
    show_hierarchies: bool,
    #[serde(rename = "timelineZoomLevel")]
    timeline_zoom_level: String,
    #[serde(rename = "timelineLabels")]
    timeline_labels: Box<serde_json::value::RawValue>,
    timestamps: Vec<String>,
    #[serde(
        rename = "displayRepresentation",
        skip_serializing_if = "Option::is_none"
    )]
    display_representation: Option<String>,
    #[serde(rename = "highlightingMode")]
    highlighting_mode: String,
    #[serde(rename = "_embedded")]
    embedded: QueryDefaultEmbeddedHal,
    #[serde(rename = "_links")]
    links: QueryDefaultLinksHal,
}

#[derive(Debug, Serialize)]
struct QueryCollectionEmbeddedHal {
    elements: Vec<QueryDetailHal>,
}

#[derive(Debug, Serialize)]
struct QueryCollectionLinksHal {
    #[serde(rename = "self")]
    self_link: HalLink,
}

#[derive(Debug, Serialize)]
struct QueryCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: usize,
    count: usize,
    #[serde(rename = "_embedded")]
    embedded: QueryCollectionEmbeddedHal,
    #[serde(rename = "_links")]
    links: QueryCollectionLinksHal,
}

#[derive(Debug, Serialize)]
struct QueryDetailHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    starred: bool,
    id: i64,
    name: String,
    #[serde(rename = "createdAt")]
    created_at: String,
    #[serde(rename = "updatedAt")]
    updated_at: String,
    filters: Vec<QueryFilterInstanceHal>,
    #[serde(rename = "includeSubprojects")]
    include_subprojects: bool,
    sums: bool,
    public: bool,
    hidden: bool,
    #[serde(rename = "timelineVisible")]
    timeline_visible: bool,
    #[serde(rename = "showHierarchies")]
    show_hierarchies: bool,
    #[serde(rename = "timelineZoomLevel")]
    timeline_zoom_level: String,
    #[serde(rename = "timelineLabels")]
    timeline_labels: Box<serde_json::value::RawValue>,
    timestamps: Vec<String>,
    #[serde(
        rename = "displayRepresentation",
        skip_serializing_if = "Option::is_none"
    )]
    display_representation: Option<String>,
    #[serde(rename = "highlightingMode")]
    highlighting_mode: String,
    #[serde(rename = "_embedded", skip_serializing_if = "Option::is_none")]
    embedded: Option<QueryDetailEmbeddedHal>,
    #[serde(rename = "_links")]
    links: QueryDetailLinksHal,
}

#[derive(Debug, Serialize)]
struct WeekDayLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
}

#[derive(Debug, Serialize)]
struct WeekDayHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    day: i64,
    name: String,
    working: bool,
    #[serde(rename = "_links")]
    links: WeekDayLinks,
}

#[derive(Debug, Serialize)]
struct EmbeddedWeekDays {
    elements: Vec<WeekDayHal>,
}

#[derive(Debug, Serialize)]
struct WeekDayCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: usize,
    count: usize,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedWeekDays,
    #[serde(rename = "_links")]
    links: CollectionLinks,
}

#[derive(Debug, Serialize)]
struct NonWorkingDayHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    name: String,
    date: String,
    #[serde(rename = "_links")]
    links: WeekDayLinks,
}

#[derive(Debug, Serialize)]
struct EmbeddedNonWorkingDays {
    elements: Vec<NonWorkingDayHal>,
}

#[derive(Debug, Serialize)]
struct NonWorkingDayCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: usize,
    count: usize,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedNonWorkingDays,
    #[serde(rename = "_links")]
    links: CollectionLinks,
}

fn week_day_hal(view: oprs_application::WeekDayView, api_root: &str) -> WeekDayHal {
    WeekDayHal {
        type_: "WeekDay",
        day: view.day,
        name: view.name.clone(),
        working: view.working,
        links: WeekDayLinks {
            self_link: HalLink {
                href: format!("{api_root}/days/week/{}", view.day),
                title: Some(view.name),
                rel_type: None,
                method: None,
            },
        },
    }
}

fn non_working_day_hal(
    view: oprs_application::NonWorkingDayView,
    api_root: &str,
) -> NonWorkingDayHal {
    NonWorkingDayHal {
        type_: "NonWorkingDay",
        id: view.id,
        name: view.name.clone(),
        date: view.date.clone(),
        links: WeekDayLinks {
            self_link: HalLink {
                href: format!("{api_root}/days/non_working/{}", view.date),
                title: Some(view.name),
                rel_type: None,
                method: None,
            },
        },
    }
}

#[derive(Debug, Serialize)]
struct EmbeddedCategories {
    elements: Vec<CategoryHal>,
}

#[derive(Debug, Serialize)]
struct CategoryCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: usize,
    count: usize,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedCategories,
    #[serde(rename = "_links")]
    links: CollectionLinks,
}

fn category_hal(view: CategoryView, api_root: &str) -> CategoryHal {
    let self_href = format!("{api_root}/categories/{}", view.id);
    let project_href = format!("{api_root}/projects/{}", view.project_id);
    let default_assignee = view.default_assignee.map(|(id, name)| HalLink {
        href: format!("{api_root}/users/{id}"),
        title: Some(name),
        rel_type: None,
        method: None,
    });
    CategoryHal {
        type_: "Category",
        id: view.id,
        name: view.name.clone(),
        links: CategoryLinks {
            self_link: HalLink {
                href: self_href,
                title: Some(view.name),
                rel_type: None,
                method: None,
            },
            project: HalLink {
                href: project_href,
                title: Some(view.project_name),
                rel_type: None,
                method: None,
            },
            default_assignee,
        },
    }
}

#[derive(Debug, Serialize)]
struct EmbeddedDefiningProject {
    #[serde(rename = "definingProject")]
    defining_project: ProjectHal,
}

#[derive(Debug, Serialize)]
struct VersionLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    schema: HalLink,
    #[serde(skip_serializing_if = "Option::is_none")]
    update: Option<HalLink>,
    #[serde(rename = "updateImmediately", skip_serializing_if = "Option::is_none")]
    update_immediately: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    delete: Option<HalLink>,
    #[serde(rename = "availableInProjects")]
    available_in_projects: HalLink,
    #[serde(rename = "definingProject", skip_serializing_if = "Option::is_none")]
    defining_project: Option<HalLink>,
}

#[derive(Debug, Serialize)]
struct VersionHal {
    #[serde(rename = "_embedded", skip_serializing_if = "Option::is_none")]
    embedded: Option<EmbeddedDefiningProject>,
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    name: String,
    description: FormattedTextHal,
    #[serde(rename = "startDate")]
    start_date: Option<String>,
    #[serde(rename = "endDate")]
    end_date: Option<String>,
    status: Option<String>,
    sharing: Option<String>,
    #[serde(rename = "createdAt")]
    created_at: Option<String>,
    #[serde(rename = "updatedAt")]
    updated_at: Option<String>,
    #[serde(rename = "_links")]
    links: VersionLinks,
}

fn version_hal(view: VersionView, api_root: &str) -> VersionHal {
    let version_href = format!("{api_root}/versions/{}", view.id);
    let method_link = |href: String, method: &str| HalLink {
        href,
        title: None,
        rel_type: None,
        method: Some(method.to_string()),
    };
    let embedded = view
        .defining_project
        .map(|project| EmbeddedDefiningProject {
            defining_project: project_hal_inner(project, api_root, false),
        });
    let update = view
        .can_manage_versions
        .then(|| method_link(format!("{version_href}/form"), "post"));
    let update_immediately = view
        .can_manage_versions
        .then(|| method_link(version_href.clone(), "patch"));
    let delete = view
        .can_manage_versions
        .then(|| method_link(version_href.clone(), "delete"));
    let defining_project = Some(HalLink {
        href: format!("{api_root}/projects/{}", view.project_id),
        title: Some(view.project_name.clone()),
        rel_type: None,
        method: None,
    });
    let description = FormattedTextHal {
        format: "plain",
        raw: view.description.clone(),
        html: view.description,
    };
    VersionHal {
        embedded,
        type_: "Version",
        id: view.id,
        name: view.name.clone(),
        description,
        start_date: view.start_date,
        end_date: view.end_date,
        status: view.status,
        sharing: view.sharing,
        created_at: view.created_at,
        updated_at: view.updated_at,
        links: VersionLinks {
            self_link: HalLink {
                href: version_href,
                title: Some(view.name),
                rel_type: None,
                method: None,
            },
            schema: HalLink::new(format!("{api_root}/versions/schema")),
            update,
            update_immediately,
            delete,
            available_in_projects: HalLink::new(format!(
                "{api_root}/versions/{}/workspaces",
                view.id
            )),
            defining_project,
        },
    }
}

#[derive(Debug, Serialize)]
struct EmbeddedVersions {
    elements: Vec<VersionHal>,
}

#[derive(Debug, Serialize)]
struct VersionCollectionLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    #[serde(
        rename = "createVersionImmediately",
        skip_serializing_if = "Option::is_none"
    )]
    create_version_immediately: Option<HalLink>,
    #[serde(rename = "createVersion", skip_serializing_if = "Option::is_none")]
    create_version: Option<HalLink>,
}

#[derive(Debug, Serialize)]
struct VersionCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedVersions,
    #[serde(rename = "_links")]
    links: VersionCollectionLinks,
}

fn filters_sort_query(filters_json: &str, sort_json: Option<&str>) -> String {
    let mut query = format!("filters={}", encode_query_component(filters_json));
    if let Some(sort_json) = sort_json {
        query.push_str("&sortBy=");
        query.push_str(&encode_query_component(sort_json));
    }
    query
}

fn raw_query_pairs_last_wins(raw: Option<&str>) -> Vec<(String, String)> {
    let mut entries: Vec<(String, String)> = Vec::new();
    for pair in raw.unwrap_or("").split('&').filter(|part| !part.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = percent_decode_form(key);
        let value = percent_decode_form(value);
        if let Some(existing) = entries.iter_mut().find(|(existing, _)| *existing == key) {
            existing.1 = value;
        } else {
            entries.push((key, value));
        }
    }
    entries
}

fn project_versions_query_params(raw: Option<&str>) -> ProjectVersionQueryParams {
    let entries = raw_query_pairs_last_wins(raw);
    let get = |wanted: &str| {
        entries
            .iter()
            .find(|(key, _)| key == wanted)
            .map(|(_, value)| value.clone())
    };
    ProjectVersionQueryParams {
        filters: get("filters"),
        sort_by: get("sortBy"),
        group_by: get("groupBy"),
    }
}

fn project_versions_self_query(raw: Option<&str>) -> String {
    let mut entries = raw_query_pairs_last_wins(raw);
    entries.retain(|(key, _)| key != "id");
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    entries
        .into_iter()
        .map(|(key, value)| {
            format!(
                "{}={}",
                encode_query_component(&key),
                encode_query_component(&value)
            )
        })
        .collect::<Vec<_>>()
        .join("&")
}

#[derive(Debug, Serialize)]
struct WikiAttachmentsHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedWikiAttachmentElements,
    #[serde(rename = "_links")]
    links: CollectionLinks,
}

#[derive(Debug, Serialize)]
struct EmbeddedWikiAttachmentElements {
    elements: Vec<serde_json::Value>,
}

#[derive(Debug, Serialize)]
struct EmbeddedWikiPage {
    attachments: WikiAttachmentsHal,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<ProjectHal>,
}

#[derive(Debug, Serialize)]
struct WikiPageLinks {
    attachments: HalLink,
    #[serde(rename = "addAttachment", skip_serializing_if = "Option::is_none")]
    add_attachment: Option<HalLink>,
    #[serde(rename = "self")]
    self_link: HalLink,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<HalLink>,
}

#[derive(Debug, Serialize)]
struct WikiPageHal {
    #[serde(rename = "_embedded")]
    embedded: EmbeddedWikiPage,
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    title: String,
    #[serde(rename = "_links")]
    links: WikiPageLinks,
}

fn wiki_page_hal(view: WikiPageView, api_root: &str) -> WikiPageHal {
    let attachments_href = format!("{api_root}/wiki_pages/{}/attachments", view.id);
    let attachments = WikiAttachmentsHal {
        type_: "Collection",
        total: view.attachments_total,
        count: 0,
        embedded: EmbeddedWikiAttachmentElements {
            elements: Vec::new(),
        },
        links: CollectionLinks {
            self_link: HalLink::new(attachments_href.clone()),
        },
    };
    let project_hal = view
        .project
        .map(|project| project_hal_inner(project, api_root, false));
    let project_link = project_hal.as_ref().map(|project| HalLink {
        href: format!("{api_root}/projects/{}", project.id),
        title: project.name.clone(),
        rel_type: None,
        method: None,
    });
    let add_attachment = view.can_add_attachment.then(|| HalLink {
        href: attachments_href.clone(),
        title: None,
        rel_type: None,
        method: Some("post".to_string()),
    });
    WikiPageHal {
        embedded: EmbeddedWikiPage {
            attachments,
            project: project_hal,
        },
        type_: "WikiPage",
        id: view.id,
        title: view.title,
        links: WikiPageLinks {
            attachments: HalLink::new(attachments_href),
            add_attachment,
            self_link: HalLink::new(format!("{api_root}/wiki_pages/{}", view.id)),
            project: project_link,
        },
    }
}

#[derive(Debug, Serialize)]
struct EmbeddedNews {
    project: ProjectHal,
    author: UserHal,
}

#[derive(Debug, Serialize)]
struct NewsLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    author: HalLink,
    #[serde(rename = "updateImmediately", skip_serializing_if = "Option::is_none")]
    update_immediately: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    delete: Option<HalLink>,
    project: HalLink,
}

#[derive(Debug, Serialize)]
struct NewsHal {
    #[serde(rename = "_embedded", skip_serializing_if = "Option::is_none")]
    embedded: Option<EmbeddedNews>,
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    title: String,
    summary: String,
    description: FormattedTextHal,
    #[serde(rename = "createdAt")]
    created_at: Option<String>,
    #[serde(rename = "updatedAt")]
    updated_at: Option<String>,
    #[serde(rename = "_links")]
    links: NewsLinks,
}

fn news_hal(view: NewsView, api_root: &str) -> NewsHal {
    let news_href = format!("{api_root}/news/{}", view.id);
    let method_link = |href: String, method: &str| HalLink {
        href,
        title: None,
        rel_type: None,
        method: Some(method.to_string()),
    };
    let embedded = match (view.embedded_project, view.embedded_author) {
        (Some(project), Some(author)) => Some(EmbeddedNews {
            project: project_hal_inner(project, api_root, false),
            author: user_hal(author, api_root),
        }),
        _ => None,
    };
    let update_immediately = view
        .can_manage_news
        .then(|| method_link(news_href.clone(), "patch"));
    let delete = view
        .can_manage_news
        .then(|| method_link(news_href.clone(), "delete"));
    let description = FormattedTextHal {
        format: "markdown",
        raw: view.description.raw.clone(),
        html: view.description.html.clone(),
    };
    NewsHal {
        embedded,
        type_: "News",
        id: view.id,
        title: view.title.clone(),
        summary: view.summary,
        description,
        created_at: view.created_at,
        updated_at: view.updated_at,
        links: NewsLinks {
            self_link: HalLink {
                href: news_href,
                title: Some(view.title),
                rel_type: None,
                method: None,
            },
            author: HalLink {
                href: format!("{api_root}/users/{}", view.author_id),
                title: Some(view.author_name),
                rel_type: None,
                method: None,
            },
            update_immediately,
            delete,
            project: HalLink {
                href: format!("{api_root}/projects/{}", view.project_id),
                title: Some(view.project_name),
                rel_type: None,
                method: None,
            },
        },
    }
}

#[derive(Debug, Serialize)]
struct EmbeddedNewsList {
    elements: Vec<NewsHal>,
}

#[derive(Debug, Serialize)]
struct NewsCollectionPageHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "pageSize")]
    page_size: i64,
    offset: i64,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedNewsList,
    #[serde(rename = "_links")]
    links: OffsetCollectionLinks,
}

#[derive(Debug, Serialize)]
struct EmbeddedMembership {
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<ProjectHal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    principal: Option<UserHal>,
    roles: Vec<RoleHal>,
}

#[derive(Debug, Serialize)]
struct MembershipLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    schema: HalLink,
    #[serde(skip_serializing_if = "Option::is_none")]
    update: Option<HalLink>,
    #[serde(rename = "updateImmediately", skip_serializing_if = "Option::is_none")]
    update_immediately: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    principal: Option<HalLink>,
    roles: Vec<HalLink>,
}

#[derive(Debug, Serialize)]
struct MembershipHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    #[serde(rename = "createdAt")]
    created_at: Option<String>,
    #[serde(rename = "updatedAt")]
    updated_at: Option<String>,
    #[serde(rename = "_embedded", skip_serializing_if = "Option::is_none")]
    embedded: Option<EmbeddedMembership>,
    #[serde(rename = "_links")]
    links: MembershipLinks,
}

fn membership_hal(view: MembershipView, api_root: &str) -> MembershipHal {
    let membership_href = format!("{api_root}/memberships/{}", view.id);
    let method_link = |href: String, method: &str| HalLink {
        href,
        title: None,
        rel_type: None,
        method: Some(method.to_string()),
    };
    let update = view
        .can_manage_members
        .then(|| method_link(format!("{membership_href}/form"), "post"));
    let update_immediately = view
        .can_manage_members
        .then(|| method_link(membership_href.clone(), "patch"));
    let embedded = view.embedded_project.map(|project| {
        let project_hal = project_hal_inner(project, api_root, false);
        let principal_hal = view
            .embedded_principal
            .map(|principal| user_hal(principal, api_root));
        let roles = view
            .roles
            .iter()
            .cloned()
            .map(|role| role_hal(role, api_root))
            .collect();
        EmbeddedMembership {
            project: Some(project_hal),
            principal: principal_hal,
            roles,
        }
    });
    let project_link = view.project_id.map(|project_id| HalLink {
        href: format!("{api_root}/projects/{project_id}"),
        title: view.project_name.clone(),
        rel_type: None,
        method: None,
    });
    let principal_link = view.principal_id.map(|principal_id| HalLink {
        href: format!("{api_root}/users/{principal_id}"),
        title: view.principal_name.clone(),
        rel_type: None,
        method: None,
    });
    let role_links = view
        .roles
        .iter()
        .map(|role| HalLink {
            href: format!("{api_root}/roles/{}", role.id),
            title: Some(role.name.clone()),
            rel_type: None,
            method: None,
        })
        .collect();
    MembershipHal {
        type_: "Membership",
        id: view.id,
        created_at: view.created_at,
        updated_at: view.updated_at,
        embedded,
        links: MembershipLinks {
            self_link: HalLink {
                href: membership_href,
                title: view.principal_name,
                rel_type: None,
                method: None,
            },
            schema: HalLink::new(format!("{api_root}/memberships/schema")),
            update,
            update_immediately,
            project: project_link,
            principal: principal_link,
            roles: role_links,
        },
    }
}

#[derive(Debug, Serialize)]
struct EmbeddedMemberships {
    elements: Vec<MembershipHal>,
}

#[derive(Debug, Serialize)]
struct MembershipCollectionPageHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "pageSize")]
    page_size: i64,
    offset: i64,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedMemberships,
    #[serde(rename = "_links")]
    links: OffsetCollectionLinks,
}

#[derive(Debug, Serialize)]
struct PhaseDefinitionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    name: String,
    #[serde(rename = "startGate")]
    start_gate: bool,
    #[serde(rename = "startGateName")]
    start_gate_name: Option<String>,
    #[serde(rename = "finishGate")]
    finish_gate: bool,
    #[serde(rename = "finishGateName")]
    finish_gate_name: Option<String>,
    #[serde(rename = "createdAt")]
    created_at: Option<String>,
    #[serde(rename = "updatedAt")]
    updated_at: Option<String>,
    #[serde(rename = "_links")]
    links: StatusLinks,
}

fn phase_definition_hal(view: PhaseDefinitionView, api_root: &str) -> PhaseDefinitionHal {
    let href = format!("{api_root}/project_phase_definitions/{}", view.id);
    PhaseDefinitionHal {
        type_: "ProjectPhaseDefinition",
        id: view.id,
        name: view.name.clone(),
        start_gate: view.start_gate,
        start_gate_name: view.start_gate_name,
        finish_gate: view.finish_gate,
        finish_gate_name: view.finish_gate_name,
        created_at: view.created_at,
        updated_at: view.updated_at,
        links: StatusLinks {
            self_link: HalLink {
                href,
                title: Some(view.name),
                rel_type: None,
                method: None,
            },
        },
    }
}

#[derive(Debug, Serialize)]
struct EmbeddedPhaseDefinitions {
    elements: Vec<PhaseDefinitionHal>,
}

#[derive(Debug, Serialize)]
struct PhaseDefinitionCollectionPageHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "pageSize")]
    page_size: i64,
    offset: i64,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedPhaseDefinitions,
    #[serde(rename = "_links")]
    links: OffsetCollectionLinks,
}

#[derive(Debug, Serialize)]
struct ProjectPhaseLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    definition: HalLink,
    project: HalLink,
}

#[derive(Debug, Serialize)]
struct ProjectPhaseHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    name: String,
    active: bool,
    #[serde(rename = "createdAt")]
    created_at: Option<String>,
    #[serde(rename = "updatedAt")]
    updated_at: Option<String>,
    #[serde(rename = "_links")]
    links: ProjectPhaseLinks,
}

fn project_phase_hal(view: ProjectPhaseView, api_root: &str) -> ProjectPhaseHal {
    let href = format!("{api_root}/project_phases/{}", view.id);
    ProjectPhaseHal {
        type_: "ProjectPhase",
        id: view.id,
        name: view.name.clone(),
        active: view.active,
        created_at: view.created_at,
        updated_at: view.updated_at,
        links: ProjectPhaseLinks {
            self_link: HalLink {
                href,
                title: Some(view.name.clone()),
                rel_type: None,
                method: None,
            },
            definition: HalLink {
                href: format!(
                    "{api_root}/project_phase_definitions/{}",
                    view.definition_id
                ),
                title: Some(view.definition_name),
                rel_type: None,
                method: None,
            },
            project: HalLink {
                href: format!("{api_root}/projects/{}", view.project_id),
                title: Some(view.project_name),
                rel_type: None,
                method: None,
            },
        },
    }
}

#[derive(Debug, Serialize)]
struct OAuthRedirectLink {
    href: String,
}

#[derive(Debug, Serialize)]
struct OAuthApplicationLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    #[serde(skip_serializing_if = "Option::is_none")]
    owner: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    integration: Option<HalLink>,
    #[serde(rename = "redirectUri")]
    redirect_uri: Vec<OAuthRedirectLink>,
}

#[derive(Debug, Serialize)]
struct OAuthApplicationHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    name: String,
    #[serde(rename = "clientId")]
    client_id: String,
    confidential: bool,
    #[serde(rename = "createdAt")]
    created_at: Option<String>,
    #[serde(rename = "updatedAt")]
    updated_at: Option<String>,
    scopes: Vec<String>,
    #[serde(rename = "_links")]
    links: OAuthApplicationLinks,
}

fn oauth_application_hal(view: OAuthApplicationView, api_root: &str) -> OAuthApplicationHal {
    let href = format!("{api_root}/oauth_applications/{}", view.id);
    let owner = view.owner.map(|(id, name)| HalLink {
        href: format!("{api_root}/users/{id}"),
        title: Some(name),
        rel_type: None,
        method: None,
    });
    let redirect_uri = view
        .redirect_uris
        .into_iter()
        .map(|href| OAuthRedirectLink { href })
        .collect();
    OAuthApplicationHal {
        type_: "OAuthApplication",
        id: view.id,
        name: view.name.clone(),
        client_id: view.client_id,
        confidential: view.confidential,
        created_at: view.created_at,
        updated_at: view.updated_at,
        scopes: view.scopes,
        links: OAuthApplicationLinks {
            self_link: HalLink {
                href,
                title: Some(view.name),
                rel_type: None,
                method: None,
            },
            owner,
            integration: None,
            redirect_uri,
        },
    }
}

#[derive(Debug, Serialize)]
struct HelpTextHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    attribute: String,
    #[serde(rename = "attributeFieldName", skip_serializing_if = "Option::is_none")]
    attribute_field_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    caption: Option<String>,
    scope: String,
    #[serde(rename = "helpText")]
    help_text: FormattedTextHal,
    #[serde(rename = "_links")]
    links: StatusLinks,
}

fn help_text_hal(view: HelpTextView, api_root: &str) -> HelpTextHal {
    let href = format!("{api_root}/help_texts/{}", view.id);
    HelpTextHal {
        type_: "HelpText",
        id: view.id,
        attribute: view.attribute,
        attribute_field_name: None,
        caption: view.caption,
        scope: view.scope,
        help_text: FormattedTextHal {
            format: "markdown",
            raw: view.help_text.raw.clone(),
            html: view.help_text.html.clone(),
        },
        links: StatusLinks {
            self_link: HalLink::new(href),
        },
    }
}

#[derive(Debug, Serialize)]
struct EmbeddedHelpTexts {
    elements: Vec<HelpTextHal>,
}

#[derive(Debug, Serialize)]
struct HelpTextCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: usize,
    count: usize,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedHelpTexts,
    #[serde(rename = "_links")]
    links: CollectionLinks,
}

#[derive(Debug, Serialize)]
struct ActivityDetailHal {
    format: &'static str,
    raw: String,
    html: String,
}

#[derive(Debug, Serialize)]
struct ActivityCommentHal {
    format: &'static str,
    raw: String,
    html: String,
}

#[derive(Debug, Serialize)]
struct ActivityLinksHal {
    attachments: HalLink,
    #[serde(rename = "addAttachment", skip_serializing_if = "Option::is_none")]
    add_attachment: Option<HalLink>,
    #[serde(rename = "self")]
    self_link: HalLink,
    #[serde(rename = "workPackage")]
    work_package: HalLink,
    user: HalLink,
    update: HalLink,
    #[serde(rename = "emojiReactions")]
    emoji_reactions: HalLink,
}

#[derive(Debug, Serialize)]
struct EmptyEmbeddedElements {
    elements: Vec<serde_json::Value>,
}

#[derive(Debug, Serialize)]
struct ActivitySubCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: usize,
    count: usize,
    #[serde(rename = "_embedded")]
    embedded: EmptyEmbeddedElements,
    #[serde(rename = "_links")]
    links: CollectionLinks,
}

#[derive(Debug, Serialize)]
struct ActivityDetailEmbeddedHal {
    attachments: ActivitySubCollectionHal,
    #[serde(rename = "workPackage")]
    work_package: WorkPackageHal,
    #[serde(rename = "emojiReactions")]
    emoji_reactions: ActivitySubCollectionHal,
}

#[derive(Debug, Serialize)]
struct ActivityHal {
    details: Vec<ActivityDetailHal>,
    #[serde(rename = "_embedded", skip_serializing_if = "Option::is_none")]
    embedded: Option<ActivityDetailEmbeddedHal>,
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    comment: ActivityCommentHal,
    version: i32,
    internal: bool,
    #[serde(rename = "createdAt")]
    created_at: Option<String>,
    #[serde(rename = "updatedAt")]
    updated_at: Option<String>,
    #[serde(rename = "_links")]
    links: ActivityLinksHal,
}

fn activity_links(
    api_root: &str,
    id: i64,
    can_add_attachment: bool,
    work_package_id: i64,
    work_package_subject: &str,
    user_id: i64,
) -> ActivityLinksHal {
    let href = format!("{api_root}/activities/{id}");
    ActivityLinksHal {
        attachments: HalLink::new(format!("{href}/attachments")),
        add_attachment: can_add_attachment.then(|| HalLink {
            href: format!("{href}/attachments"),
            title: None,
            rel_type: None,
            method: Some("post".to_string()),
        }),
        self_link: HalLink::new(href.clone()),
        work_package: HalLink {
            href: format!("{api_root}/work_packages/{work_package_id}"),
            title: Some(work_package_subject.to_string()),
            rel_type: None,
            method: None,
        },
        user: HalLink::new(format!("{api_root}/users/{user_id}")),
        update: HalLink {
            href: href.clone(),
            title: None,
            rel_type: None,
            method: Some("patch".to_string()),
        },
        emoji_reactions: HalLink::new(format!("{href}/emoji_reactions")),
    }
}

#[derive(Debug, Serialize)]
struct EmbeddedActivities {
    elements: Vec<ActivityHal>,
}

#[derive(Debug, Serialize)]
struct ActivityCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: usize,
    count: usize,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedActivities,
    #[serde(rename = "_links")]
    links: CollectionLinks,
}

#[derive(Debug, Serialize)]
struct RelationDeleteLink {
    href: String,
    method: String,
    title: String,
}

#[derive(Debug, Serialize)]
struct RelationLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    #[serde(rename = "updateImmediately", skip_serializing_if = "Option::is_none")]
    update_immediately: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    delete: Option<RelationDeleteLink>,
    from: HalLink,
    to: HalLink,
}

#[derive(Debug, Serialize)]
struct RelationHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    name: String,
    #[serde(rename = "type")]
    relation_type: String,
    #[serde(rename = "reverseType")]
    reverse_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    lag: Option<Option<i32>>,
    description: Option<String>,
    #[serde(rename = "_links")]
    links: RelationLinks,
}

fn relation_links(view: &RelationView, api_root: &str) -> RelationLinks {
    let href = format!("{api_root}/relations/{}", view.id);
    let update_immediately = view.can_manage.then(|| HalLink {
        href: href.clone(),
        title: None,
        rel_type: None,
        method: Some("patch".to_string()),
    });
    let delete = view.can_manage.then(|| RelationDeleteLink {
        href: href.clone(),
        method: "delete".to_string(),
        title: "Remove relation".to_string(),
    });
    RelationLinks {
        self_link: HalLink::new(href),
        update_immediately,
        delete,
        from: HalLink {
            href: format!("{api_root}/work_packages/{}", view.from_id),
            title: Some(view.from_subject.clone()),
            rel_type: None,
            method: None,
        },
        to: HalLink {
            href: format!("{api_root}/work_packages/{}", view.to_id),
            title: Some(view.to_subject.clone()),
            rel_type: None,
            method: None,
        },
    }
}

fn relation_hal(view: RelationView, api_root: &str) -> RelationHal {
    let links = relation_links(&view, api_root);
    let lag = if view.show_lag { Some(view.lag) } else { None };
    RelationHal {
        type_: "Relation",
        id: view.id,
        name: view.name,
        relation_type: view.relation_type,
        reverse_type: view.reverse_type,
        lag,
        description: view.description,
        links,
    }
}

#[derive(Debug, Serialize)]
struct EmbeddedRelationWorkPackages {
    from: WorkPackageHal,
    to: WorkPackageHal,
}

#[derive(Debug, Serialize)]
struct RelationDetailHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    name: String,
    #[serde(rename = "type")]
    relation_type: String,
    #[serde(rename = "reverseType")]
    reverse_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    lag: Option<Option<i32>>,
    description: Option<String>,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedRelationWorkPackages,
    #[serde(rename = "_links")]
    links: RelationLinks,
}

fn relation_detail_hal(view: RelationDetailView, api_root: &str) -> RelationDetailHal {
    let links = relation_links(&view.relation, api_root);
    let lag = if view.relation.show_lag {
        Some(view.relation.lag)
    } else {
        None
    };
    let from = work_package_hal(view.from, api_root, false);
    let to = work_package_hal(view.to, api_root, false);
    RelationDetailHal {
        type_: "Relation",
        id: view.relation.id,
        name: view.relation.name,
        relation_type: view.relation.relation_type,
        reverse_type: view.relation.reverse_type,
        lag,
        description: view.relation.description,
        embedded: EmbeddedRelationWorkPackages { from, to },
        links,
    }
}

#[derive(Debug, Serialize)]
struct EmbeddedRelations {
    elements: Vec<RelationHal>,
}

#[derive(Debug, Serialize)]
struct RelationCollectionPageHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "pageSize")]
    page_size: i64,
    offset: i64,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedRelations,
    #[serde(rename = "_links")]
    links: OffsetCollectionLinks,
}

#[derive(Debug, Serialize)]
struct LabelHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    name: String,
    #[serde(rename = "createdAt")]
    created_at: Option<String>,
    #[serde(rename = "updatedAt")]
    updated_at: Option<String>,
    #[serde(rename = "_links")]
    links: StatusLinks,
}

fn label_hal(view: LabelView, api_root: &str) -> LabelHal {
    let href = format!("{api_root}/labels/{}", view.id);
    LabelHal {
        type_: "Label",
        id: view.id,
        name: view.name.clone(),
        created_at: view.created_at,
        updated_at: view.updated_at,
        links: StatusLinks {
            self_link: HalLink {
                href,
                title: Some(view.name),
                rel_type: None,
                method: None,
            },
        },
    }
}

#[derive(Debug, Serialize)]
struct EmbeddedLabels {
    elements: Vec<LabelHal>,
}

#[derive(Debug, Serialize)]
struct LabelCollectionPageHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "pageSize")]
    page_size: i64,
    offset: i64,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedLabels,
    #[serde(rename = "_links")]
    links: OffsetCollectionLinks,
}

#[derive(Debug, Serialize)]
struct TypedTitleLink {
    href: String,
    #[serde(rename = "type")]
    rel_type: &'static str,
    title: String,
}

#[derive(Debug, Serialize)]
struct MethodTitleLink {
    href: String,
    method: &'static str,
    title: String,
}

#[derive(Debug, Serialize)]
struct WatchPayload {
    user: HalLink,
}

#[derive(Debug, Serialize)]
struct AddWatcherLink {
    href: String,
    method: &'static str,
    payload: WatchPayload,
    templated: bool,
}

#[derive(Debug, Serialize)]
struct RemoveWatcherLink {
    href: String,
    method: &'static str,
    templated: bool,
}

#[derive(Debug, Serialize)]
struct WatchLink {
    href: String,
    method: &'static str,
    payload: WatchPayload,
}

#[derive(Debug, Serialize)]
struct NullableHrefLink {
    href: Option<String>,
}

#[derive(Debug, Serialize)]
struct NullableTitleHrefLink {
    href: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
}

#[derive(Debug, Serialize)]
struct WorkPackageRelationsHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedRelations,
    #[serde(rename = "_links")]
    links: CollectionLinks,
}

#[derive(Debug, Serialize)]
struct EmbeddedWorkPackage {
    attachments: WikiAttachmentsHal,
    relations: WorkPackageRelationsHal,
    #[serde(rename = "type")]
    type_: TypeHal,
    priority: PriorityHal,
    project: ProjectHal,
    status: StatusHal,
    author: UserHal,
    #[serde(skip_serializing_if = "Option::is_none")]
    responsible: Option<UserHal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    assignee: Option<UserHal>,
    #[serde(rename = "targetVersions")]
    target_versions: Vec<VersionHal>,
    #[serde(rename = "observedInVersions")]
    observed_in_versions: Vec<VersionHal>,
    labels: Vec<LabelHal>,
    #[serde(rename = "customActions")]
    custom_actions: Vec<HalLink>,
}

#[derive(Debug, Serialize)]
struct TimeEntryCollectionLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    #[serde(rename = "jumpTo")]
    jump_to: TemplatedLink,
    #[serde(rename = "changeSize")]
    change_size: TemplatedLink,
    #[serde(rename = "previousByOffset", skip_serializing_if = "Option::is_none")]
    previous: Option<HalLink>,
    #[serde(rename = "nextByOffset", skip_serializing_if = "Option::is_none")]
    next: Option<HalLink>,
    #[serde(rename = "createTimeEntry", skip_serializing_if = "Option::is_none")]
    create_time_entry: Option<HalLink>,
    #[serde(
        rename = "createTimeEntryImmediately",
        skip_serializing_if = "Option::is_none"
    )]
    create_time_entry_immediately: Option<HalLink>,
}

#[derive(Debug, Serialize)]
struct TimeEntryCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "pageSize")]
    page_size: i64,
    offset: i64,
    #[serde(rename = "_embedded")]
    embedded: EmptyEmbeddedElements,
    #[serde(rename = "_links")]
    links: TimeEntryCollectionLinks,
}

#[derive(Debug, Serialize)]
struct TimeEntriesActivityProjectLink {
    href: String,
    title: String,
}

#[derive(Debug, Serialize)]
struct TimeEntriesActivityLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    projects: Vec<TimeEntriesActivityProjectLink>,
}

#[derive(Debug, Serialize)]
struct EmbeddedTimeEntriesActivityProjects {
    projects: Vec<ProjectHal>,
}

#[derive(Debug, Serialize)]
struct TimeEntriesActivityHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    name: String,
    position: Option<i32>,
    #[serde(rename = "default")]
    is_default: bool,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedTimeEntriesActivityProjects,
    #[serde(rename = "_links")]
    links: TimeEntriesActivityLinks,
}

#[derive(Debug, Serialize)]
struct WorkPackageLinks {
    attachments: HalLink,
    #[serde(rename = "addAttachment", skip_serializing_if = "Option::is_none")]
    add_attachment: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    update: Option<HalLink>,
    schema: HalLink,
    #[serde(rename = "updateImmediately", skip_serializing_if = "Option::is_none")]
    update_immediately: Option<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    delete: Option<HalLink>,
    #[serde(rename = "move", skip_serializing_if = "Option::is_none")]
    move_link: Option<TypedTitleLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    copy: Option<TypedTitleLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pdf: Option<TypedTitleLink>,
    #[serde(rename = "exportPdf", skip_serializing_if = "Option::is_none")]
    export_pdf: Option<TypedTitleLink>,
    #[serde(rename = "generate_pdf", skip_serializing_if = "Option::is_none")]
    generate_pdf: Option<TypedTitleLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    atom: Option<TypedTitleLink>,
    markdown: TypedTitleLink,
    #[serde(rename = "availableRelationCandidates")]
    available_relation_candidates: HalLink,
    #[serde(rename = "configureForm", skip_serializing_if = "Option::is_none")]
    configure_form: Option<TypedTitleLink>,
    activities: HalLink,
    #[serde(rename = "availableWatchers", skip_serializing_if = "Option::is_none")]
    available_watchers: Option<HalLink>,
    relations: HalLink,
    #[serde(skip_serializing_if = "Option::is_none")]
    watchers: Option<HalLink>,
    #[serde(rename = "addWatcher", skip_serializing_if = "Option::is_none")]
    add_watcher: Option<AddWatcherLink>,
    #[serde(rename = "removeWatcher", skip_serializing_if = "Option::is_none")]
    remove_watcher: Option<RemoveWatcherLink>,
    #[serde(rename = "addRelation", skip_serializing_if = "Option::is_none")]
    add_relation: Option<MethodTitleLink>,
    #[serde(rename = "addChild", skip_serializing_if = "Option::is_none")]
    add_child: Option<MethodTitleLink>,
    #[serde(rename = "changeParent", skip_serializing_if = "Option::is_none")]
    change_parent: Option<MethodTitleLink>,
    #[serde(rename = "addComment", skip_serializing_if = "Option::is_none")]
    add_comment: Option<MethodTitleLink>,
    #[serde(rename = "previewMarkup")]
    preview_markup: HalLink,
    category: NullableHrefLink,
    #[serde(rename = "type")]
    type_link: HalLink,
    priority: HalLink,
    #[serde(rename = "projectPhase", skip_serializing_if = "Option::is_none")]
    project_phase: Option<NullableHrefLink>,
    #[serde(
        rename = "projectPhaseDefinition",
        skip_serializing_if = "Option::is_none"
    )]
    project_phase_definition: Option<NullableHrefLink>,
    status: HalLink,
    author: HalLink,
    responsible: NullableHrefLink,
    assignee: NullableTitleHrefLink,
    #[serde(rename = "targetVersions")]
    target_versions: Vec<HalLink>,
    #[serde(rename = "observedInVersions")]
    observed_in_versions: Vec<HalLink>,
    labels: Vec<HalLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sprint: Option<NullableHrefLink>,
    #[serde(rename = "backlogBucket", skip_serializing_if = "Option::is_none")]
    backlog_bucket: Option<NullableHrefLink>,
    #[serde(rename = "logTime", skip_serializing_if = "Option::is_none")]
    log_time: Option<HalLink>,
    #[serde(rename = "timeEntries", skip_serializing_if = "Option::is_none")]
    time_entries: Option<HalLink>,
    #[serde(rename = "showCosts", skip_serializing_if = "Option::is_none")]
    show_costs: Option<TypedTitleLink>,
    github_pull_requests: HalLink,
    #[serde(skip_serializing_if = "Option::is_none")]
    meetings: Option<HalLink>,
    #[serde(rename = "fileLinks", skip_serializing_if = "Option::is_none")]
    file_links: Option<HalLink>,
    #[serde(rename = "addFileLink", skip_serializing_if = "Option::is_none")]
    add_file_link: Option<HalLink>,
    #[serde(rename = "self")]
    self_link: HalLink,
    watch: WatchLink,
    #[serde(skip_serializing_if = "Option::is_none")]
    children: Option<Vec<WorkPackageChildLink>>,
    ancestors: Vec<WorkPackageChildLink>,
    project: HalLink,
    parent: WorkPackageParentLink,
    #[serde(rename = "customActions")]
    custom_actions: Vec<serde_json::Value>,
    budget: NullableHrefLink,
}

#[derive(Debug, Serialize)]
struct WorkPackageParentLink {
    href: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(rename = "displayId", skip_serializing_if = "Option::is_none")]
    display_id: Option<String>,
}

#[derive(Debug, Serialize)]
struct WorkPackageChildLink {
    href: String,
    title: String,
    #[serde(rename = "displayId")]
    display_id: String,
}

#[derive(Debug, Serialize)]
struct WorkPackageHal {
    #[serde(rename = "derivedStartDate", skip_serializing_if = "Option::is_none")]
    derived_start_date: Option<Option<String>>,
    #[serde(rename = "derivedDueDate", skip_serializing_if = "Option::is_none")]
    derived_due_date: Option<Option<String>>,
    #[serde(rename = "hasProjectAttributes")]
    has_project_attributes: bool,
    #[serde(rename = "spentTime", skip_serializing_if = "Option::is_none")]
    spent_time: Option<String>,
    #[serde(rename = "laborCosts", skip_serializing_if = "Option::is_none")]
    labor_costs: Option<String>,
    #[serde(rename = "_embedded", skip_serializing_if = "Option::is_none")]
    embedded: Option<EmbeddedWorkPackage>,
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    #[serde(rename = "displayId")]
    display_id: String,
    #[serde(rename = "lockVersion")]
    lock_version: i32,
    subject: String,
    description: FormattedTextHal,
    #[serde(rename = "scheduleManually")]
    schedule_manually: bool,
    #[serde(rename = "date", skip_serializing_if = "Option::is_none")]
    date: Option<Option<String>>,
    #[serde(rename = "startDate", skip_serializing_if = "Option::is_none")]
    start_date: Option<Option<String>>,
    #[serde(rename = "dueDate", skip_serializing_if = "Option::is_none")]
    due_date: Option<Option<String>>,
    #[serde(rename = "estimatedTime")]
    estimated_time: Option<String>,
    #[serde(rename = "derivedEstimatedTime")]
    derived_estimated_time: Option<String>,
    #[serde(rename = "remainingTime", skip_serializing_if = "Option::is_none")]
    remaining_time: Option<String>,
    #[serde(rename = "derivedRemainingTime")]
    derived_remaining_time: Option<String>,
    #[serde(rename = "duration", skip_serializing_if = "Option::is_none")]
    duration: Option<Option<String>>,
    #[serde(rename = "ignoreNonWorkingDays")]
    ignore_non_working_days: bool,
    #[serde(rename = "percentageDone")]
    percentage_done: Option<i32>,
    #[serde(rename = "derivedPercentageDone")]
    derived_percentage_done: Option<i32>,
    #[serde(rename = "createdAt")]
    created_at: Option<String>,
    #[serde(rename = "updatedAt")]
    updated_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    position: Option<Option<i32>>,
    #[serde(
        rename = "storyPoints",
        skip_serializing_if = "Option::is_none",
        serialize_with = "serialize_optional_story_points"
    )]
    story_points: Option<Option<f64>>,
    #[serde(rename = "_links")]
    links: WorkPackageLinks,
}

fn serialize_optional_story_points<S>(
    value: &Option<Option<f64>>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    match value {
        Some(Some(v)) if v.fract() == 0.0 => serializer.serialize_i64(*v as i64),
        Some(Some(v)) => serializer.serialize_f64(*v),
        Some(None) | None => serializer.serialize_none(),
    }
}

fn format_iso_duration(hours: Option<f64>, _hours_per_day: i64) -> Option<String> {
    let hours = hours?;
    let per_day: i64 = 24;
    let total_minutes = (hours * 60.0).round() as i64;
    let day_minutes = per_day * 60;
    let days = total_minutes / day_minutes;
    let rem_minutes = total_minutes - days * day_minutes;
    let rem_hours = rem_minutes / 60;
    let rem_mins = rem_minutes % 60;
    if days == 0 && rem_hours == 0 && rem_mins == 0 {
        return Some("PT0S".to_string());
    }
    let mut out = String::from("P");
    if days > 0 {
        out.push_str(&format!("{days}D"));
    }
    if rem_hours > 0 || rem_mins > 0 {
        out.push('T');
        if rem_hours > 0 {
            out.push_str(&format!("{rem_hours}H"));
        }
        if rem_mins > 0 {
            out.push_str(&format!("{rem_mins}M"));
        }
    }
    Some(out)
}

fn work_package_hal(
    view: WorkPackageView,
    api_root: &str,
    include_embedded: bool,
) -> WorkPackageHal {
    let record = &view.record;
    let id = record.id;
    let subject = record.subject.clone();
    let project_id = record.project_id;
    let project_ident = view.project_view.identifier.clone().unwrap_or_default();
    let has_costs = view.enabled_modules.iter().any(|name| name == "costs");
    let has_backlogs = view.enabled_modules.iter().any(|name| name == "backlogs");
    let wp_href = format!("{api_root}/work_packages/{id}");
    let attachments_href = format!("{wp_href}/attachments");
    let method_link = |href: String, method: &str| HalLink {
        href,
        title: None,
        rel_type: None,
        method: Some(method.to_string()),
    };
    let typed_title = |href: String, rel_type: &'static str, title: String| TypedTitleLink {
        href,
        rel_type,
        title,
    };
    let method_title = |href: String, method: &'static str, title: String| MethodTitleLink {
        href,
        method,
        title,
    };
    let attachments = WikiAttachmentsHal {
        type_: "Collection",
        total: view.attachments_total,
        count: 0,
        embedded: EmbeddedWikiAttachmentElements {
            elements: Vec::new(),
        },
        links: CollectionLinks {
            self_link: HalLink::new(attachments_href.clone()),
        },
    };
    let relation_elements: Vec<RelationHal> = view
        .relations
        .iter()
        .cloned()
        .map(|relation| relation_hal(relation, api_root))
        .collect();
    let relation_count = relation_elements.len();
    let relations_embedded = WorkPackageRelationsHal {
        type_: "Collection",
        total: relation_count as i64,
        count: relation_count,
        embedded: EmbeddedRelations {
            elements: relation_elements,
        },
        links: CollectionLinks {
            self_link: HalLink::new(format!("{wp_href}/relations")),
        },
    };
    let target_version_embedded: Vec<VersionHal> = view
        .target_versions
        .iter()
        .cloned()
        .map(|version| version_hal(version, api_root))
        .collect();
    let observed_version_embedded: Vec<VersionHal> = view
        .observed_versions
        .iter()
        .cloned()
        .map(|version| version_hal(version, api_root))
        .collect();
    let label_embedded: Vec<LabelHal> = view
        .labels
        .iter()
        .cloned()
        .map(|label| label_hal(label, api_root))
        .collect();
    let embedded = EmbeddedWorkPackage {
        attachments,
        relations: relations_embedded,
        type_: type_hal(view.type_view.clone(), api_root),
        priority: priority_hal(view.priority_view.clone(), api_root),
        project: project_hal_inner(view.project_view.clone(), api_root, false),
        status: StatusHal::from_view(view.status_view.clone(), api_root),
        author: user_hal(view.author_view.clone(), api_root),
        responsible: None,
        assignee: view.assignee_view.clone().map(|u| user_hal(u, api_root)),
        target_versions: target_version_embedded,
        observed_in_versions: observed_version_embedded,
        labels: label_embedded,
        custom_actions: Vec::new(),
    };
    let target_versions_links: Vec<HalLink> = view
        .target_versions
        .iter()
        .map(|version| HalLink {
            href: format!("{api_root}/versions/{}", version.id),
            title: Some(version.name.clone()),
            rel_type: None,
            method: None,
        })
        .collect();
    let observed_versions_links: Vec<HalLink> = view
        .observed_versions
        .iter()
        .map(|version| HalLink {
            href: format!("{api_root}/versions/{}", version.id),
            title: Some(version.name.clone()),
            rel_type: None,
            method: None,
        })
        .collect();
    let labels_links: Vec<HalLink> = view
        .labels
        .iter()
        .map(|label| HalLink {
            href: format!("{api_root}/labels/{}", label.id),
            title: Some(label.name.clone()),
            rel_type: None,
            method: None,
        })
        .collect();
    let add_child = if view.is_milestone || !view.can_copy {
        None
    } else {
        Some(method_title(
            format!("{api_root}/workspaces/{project_ident}/work_packages"),
            "post",
            format!("Add child of {subject}"),
        ))
    };
    let project_phase = if view.any_phase_active && view.can_view_project_phases {
        Some(NullableHrefLink { href: None })
    } else {
        None
    };
    let project_phase_definition = view
        .can_view_project_phases
        .then_some(NullableHrefLink { href: None });
    let time_entries = if has_costs {
        let filters = format!(
            "[{{\"entity_type\":{{\"operator\":\"=\",\"values\":[\"WorkPackage\"]}}}},{{\"entity_id\":{{\"operator\":\"=\",\"values\":[\"{id}\"]}}}}]"
        );
        Some(HalLink {
            href: format!(
                "{api_root}/time_entries?filters={}",
                encode_query_component(&filters)
            ),
            title: Some("Time entries".to_string()),
            rel_type: None,
            method: None,
        })
    } else {
        None
    };
    let show_costs = if has_costs {
        let filters = encode_query_component(&format!("work_package_id = \"{id}\""));
        Some(typed_title(
            format!("/projects/{project_id}/reporting/cost_reports?filters={filters}"),
            "text/html",
            "Show cost entries".to_string(),
        ))
    } else {
        None
    };
    let links = WorkPackageLinks {
        attachments: HalLink::new(attachments_href.clone()),
        add_attachment: view
            .can_add_attachment
            .then(|| method_link(attachments_href.clone(), "post")),
        update: view
            .can_update
            .then(|| method_link(format!("{wp_href}/form"), "post")),
        schema: HalLink::new(format!(
            "{api_root}/work_packages/schemas/{project_id}-{}",
            record.type_id
        )),
        update_immediately: view
            .can_update
            .then(|| method_link(wp_href.clone(), "patch")),
        delete: view
            .can_delete
            .then(|| method_link(wp_href.clone(), "delete")),
        move_link: view.can_move.then(|| {
            typed_title(
                format!("/work_packages/{id}/move/new"),
                "text/html",
                format!("Move work package '{subject}'"),
            )
        }),
        copy: view.can_copy.then(|| {
            typed_title(
                format!("/work_packages/{id}/copy"),
                "text/html",
                format!("Copy work package '{subject}'"),
            )
        }),
        pdf: view.can_export.then(|| {
            typed_title(
                format!("/work_packages/{id}.pdf"),
                "application/pdf",
                "Export as PDF".to_string(),
            )
        }),
        export_pdf: view.can_export.then(|| {
            typed_title(
                format!("{api_root}/work_packages/{id}/pdf"),
                "application/pdf",
                "Export as PDF".to_string(),
            )
        }),
        generate_pdf: view.can_export.then(|| {
            typed_title(
                format!("/work_packages/{id}/generate_pdf_dialog"),
                "text/vnd.turbo-stream.html",
                "Generate PDF".to_string(),
            )
        }),
        atom: view.can_export.then(|| {
            typed_title(
                format!("/work_packages/{id}.atom"),
                "application/rss+xml",
                "Atom feed".to_string(),
            )
        }),
        markdown: typed_title(
            format!("/work_packages/{id}.md"),
            "text/markdown",
            "Markdown version".to_string(),
        ),
        available_relation_candidates: HalLink {
            href: format!("{api_root}/work_packages/{id}/available_relation_candidates"),
            title: Some("Potential work packages to relate to".to_string()),
            rel_type: None,
            method: None,
        },
        configure_form: view.can_configure_form.then(|| {
            typed_title(
                format!("/types/{}/form_configuration/edit", record.type_id),
                "text/html",
                "Configure form".to_string(),
            )
        }),
        activities: HalLink::new(format!("{wp_href}/activities")),
        available_watchers: view
            .can_add_watchers
            .then(|| HalLink::new(format!("{wp_href}/available_watchers"))),
        relations: HalLink::new(format!("{wp_href}/relations")),
        watchers: view
            .can_view_watchers
            .then(|| HalLink::new(format!("{wp_href}/watchers"))),
        add_watcher: view.can_add_watchers.then(|| AddWatcherLink {
            href: format!("{wp_href}/watchers"),
            method: "post",
            payload: WatchPayload {
                user: HalLink::new(format!("{api_root}/users/{{user_id}}")),
            },
            templated: true,
        }),
        remove_watcher: view.can_delete_watchers.then(|| RemoveWatcherLink {
            href: format!("{api_root}/work_packages/{id}/watchers/{{user_id}}"),
            method: "delete",
            templated: true,
        }),
        add_relation: view.can_manage_relations.then(|| {
            method_title(
                format!("{wp_href}/relations"),
                "post",
                "Add relation".to_string(),
            )
        }),
        add_child,
        change_parent: view.can_manage_subtasks.then(|| {
            method_title(
                wp_href.clone(),
                "patch",
                format!("Change parent of {subject}"),
            )
        }),
        add_comment: view.can_add_comment.then(|| {
            method_title(
                format!("{wp_href}/activities"),
                "post",
                "Add comment".to_string(),
            )
        }),
        preview_markup: method_link(
            format!("{api_root}/render/markdown?context={wp_href}"),
            "post",
        ),
        category: NullableHrefLink { href: None },
        type_link: HalLink {
            href: format!("{api_root}/types/{}", view.type_view.id),
            title: Some(view.type_view.name.clone()),
            rel_type: None,
            method: None,
        },
        priority: HalLink {
            href: format!("{api_root}/priorities/{}", view.priority_view.id),
            title: Some(view.priority_view.name.clone()),
            rel_type: None,
            method: None,
        },
        project_phase,
        project_phase_definition,
        status: HalLink {
            href: format!("{api_root}/statuses/{}", view.status_view.id),
            title: Some(view.status_view.name.clone()),
            rel_type: None,
            method: None,
        },
        author: HalLink {
            href: format!("{api_root}/users/{}", record.author_id),
            title: Some(view.author_view.name.clone()),
            rel_type: None,
            method: None,
        },
        responsible: NullableHrefLink { href: None },
        assignee: match view.assignee_view.as_ref() {
            Some(assignee) => NullableTitleHrefLink {
                href: Some(format!(
                    "{api_root}/users/{}",
                    record.assigned_to_id.unwrap_or(record.author_id)
                )),
                title: Some(assignee.name.clone()),
            },
            None => NullableTitleHrefLink {
                href: None,
                title: None,
            },
        },
        target_versions: target_versions_links,
        observed_in_versions: observed_versions_links,
        labels: labels_links,
        sprint: has_backlogs.then_some(NullableHrefLink { href: None }),
        backlog_bucket: has_backlogs.then_some(NullableHrefLink { href: None }),
        log_time: has_costs.then(|| HalLink {
            href: format!("{api_root}/time_entries"),
            title: Some(format!("Log time on work package '{subject}'")),
            rel_type: None,
            method: None,
        }),
        time_entries,
        show_costs,
        github_pull_requests: HalLink {
            href: format!("{wp_href}/github_pull_requests"),
            title: Some("GitHub pull requests".to_string()),
            rel_type: None,
            method: None,
        },
        meetings: view.can_view_meetings.then(|| HalLink {
            href: format!("/work_packages/{id}/tabs/meetings"),
            title: Some("meetings".to_string()),
            rel_type: None,
            method: None,
        }),
        file_links: view
            .can_view_file_links
            .then(|| HalLink::new(format!("{wp_href}/file_links"))),
        add_file_link: view
            .can_manage_file_links
            .then(|| method_link(format!("{wp_href}/file_links"), "post")),
        self_link: HalLink {
            href: wp_href.clone(),
            title: Some(subject.clone()),
            rel_type: None,
            method: None,
        },
        watch: WatchLink {
            href: format!("{wp_href}/watchers"),
            method: "post",
            payload: WatchPayload {
                user: HalLink::new(format!("{api_root}/users/{}", view.viewer_id)),
            },
        },
        children: (!view.children.is_empty()).then(|| {
            view.children
                .iter()
                .map(|child| WorkPackageChildLink {
                    href: format!("{api_root}/work_packages/{}", child.id),
                    title: child.subject.clone(),
                    display_id: child.id.to_string(),
                })
                .collect()
        }),
        ancestors: view
            .ancestors
            .iter()
            .map(|ancestor| WorkPackageChildLink {
                href: format!("{api_root}/work_packages/{}", ancestor.id),
                title: ancestor.subject.clone(),
                display_id: ancestor.id.to_string(),
            })
            .collect(),
        project: HalLink {
            href: format!("{api_root}/projects/{project_id}"),
            title: Some(view.project_view.name.clone().unwrap_or_default()),
            rel_type: None,
            method: None,
        },
        parent: match view.parent.as_ref() {
            Some(parent) => WorkPackageParentLink {
                href: Some(format!("{api_root}/work_packages/{}", parent.id)),
                title: Some(parent.subject.clone()),
                display_id: Some(parent.id.to_string()),
            },
            None => WorkPackageParentLink {
                href: None,
                title: None,
                display_id: None,
            },
        },
        custom_actions: Vec::new(),
        budget: NullableHrefLink { href: None },
    };
    let is_milestone = view.is_milestone;
    let date = if is_milestone {
        Some(record.due_date.clone())
    } else {
        None
    };
    let start_date = if is_milestone {
        None
    } else {
        Some(record.start_date.clone())
    };
    let due_date = if is_milestone {
        None
    } else {
        Some(record.due_date.clone())
    };
    let hours_per_day = view.hours_per_day;
    let duration = if is_milestone {
        None
    } else {
        Some(record.duration.and_then(|days| {
            format_iso_duration(Some((i64::from(days) * 24) as f64), hours_per_day)
        }))
    };
    WorkPackageHal {
        derived_start_date: if is_milestone {
            None
        } else {
            Some(record.derived_start_date.clone())
        },
        derived_due_date: if is_milestone {
            None
        } else {
            Some(record.derived_due_date.clone())
        },
        has_project_attributes: false,
        spent_time: has_costs.then(|| "PT0S".to_string()),
        labor_costs: has_costs.then(|| "0.00 €".to_string()),
        embedded: include_embedded.then_some(embedded),
        type_: "WorkPackage",
        id,
        display_id: id.to_string(),
        lock_version: record.lock_version,
        subject,
        description: FormattedTextHal {
            format: "markdown",
            raw: view.description.raw.clone(),
            html: view.description.html.clone(),
        },
        schedule_manually: record.schedule_manually,
        date,
        start_date,
        due_date,
        estimated_time: format_iso_duration(record.estimated_hours, hours_per_day),
        derived_estimated_time: format_iso_duration(record.derived_estimated_hours, hours_per_day),
        remaining_time: format_iso_duration(record.remaining_hours, hours_per_day),
        derived_remaining_time: format_iso_duration(record.derived_remaining_hours, hours_per_day),
        duration,
        ignore_non_working_days: record.ignore_non_working_days,
        percentage_done: record.done_ratio,
        derived_percentage_done: record.derived_done_ratio,
        created_at: record.created_at.clone(),
        updated_at: record.updated_at.clone(),
        position: has_backlogs.then_some(record.position),
        story_points: has_backlogs.then_some(record.story_points),
        links,
    }
}

#[derive(Debug, Serialize)]
struct GroupHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    name: String,
    #[serde(rename = "createdAt")]
    created_at: Option<String>,
    #[serde(rename = "updatedAt")]
    updated_at: Option<String>,
    #[serde(rename = "_links")]
    links: StatusLinks,
}

fn group_hal(view: GroupView, api_root: &str) -> GroupHal {
    let href = format!("{api_root}/groups/{}", view.id);
    GroupHal {
        type_: "Group",
        id: view.id,
        name: view.name.clone(),
        created_at: view.created_at,
        updated_at: view.updated_at,
        links: StatusLinks {
            self_link: HalLink {
                href,
                title: Some(view.name),
                rel_type: None,
                method: None,
            },
        },
    }
}

#[derive(Debug, Serialize)]
struct EmbeddedGroups {
    elements: Vec<GroupHal>,
}

#[derive(Debug, Serialize)]
struct GroupCollectionPageHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "pageSize")]
    page_size: i64,
    offset: i64,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedGroups,
    #[serde(rename = "_links")]
    links: OffsetCollectionLinks,
}

#[derive(Debug, Serialize)]
struct PlaceholderUserHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    id: i64,
    name: String,
    #[serde(rename = "_links")]
    links: StatusLinks,
}

fn placeholder_user_hal(view: PlaceholderUserView, api_root: &str) -> PlaceholderUserHal {
    let href = format!("{api_root}/placeholder_users/{}", view.id);
    PlaceholderUserHal {
        type_: "PlaceholderUser",
        id: view.id,
        name: view.name.clone(),
        links: StatusLinks {
            self_link: HalLink {
                href,
                title: Some(view.name),
                rel_type: None,
                method: None,
            },
        },
    }
}

#[derive(Debug, Serialize)]
struct EmbeddedPlaceholderUsers {
    elements: Vec<PlaceholderUserHal>,
}

#[derive(Debug, Serialize)]
struct PlaceholderUserCollectionPageHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    total: i64,
    count: usize,
    #[serde(rename = "pageSize")]
    page_size: i64,
    offset: i64,
    #[serde(rename = "_embedded")]
    embedded: EmbeddedPlaceholderUsers,
    #[serde(rename = "_links")]
    links: OffsetCollectionLinks,
}

#[derive(Debug, Serialize)]
struct DailyRemindersHal {
    enabled: bool,
    times: Vec<String>,
}

#[derive(Debug, Serialize)]
struct ImmediateRemindersHal {
    mentioned: bool,
    #[serde(rename = "personalReminder")]
    personal_reminder: bool,
}

#[derive(Debug, Serialize)]
struct PauseRemindersHal {
    enabled: bool,
}

#[derive(Debug, Serialize)]
struct NotificationLinks {
    project: NullableLink,
}

#[derive(Debug, Serialize)]
struct NotificationSettingHal {
    watched: bool,
    assignee: bool,
    responsible: bool,
    mentioned: bool,
    shared: bool,
    #[serde(rename = "workPackageCreated")]
    work_package_created: bool,
    #[serde(rename = "workPackageCommented")]
    work_package_commented: bool,
    #[serde(rename = "workPackageProcessed")]
    work_package_processed: bool,
    #[serde(rename = "workPackagePrioritized")]
    work_package_prioritized: bool,
    #[serde(rename = "workPackageScheduled")]
    work_package_scheduled: bool,
    #[serde(rename = "startDate")]
    start_date: Option<String>,
    #[serde(rename = "dueDate")]
    due_date: Option<String>,
    overdue: Option<String>,
    #[serde(rename = "newsAdded")]
    news_added: bool,
    #[serde(rename = "newsCommented")]
    news_commented: bool,
    #[serde(rename = "documentAdded")]
    document_added: bool,
    #[serde(rename = "forumMessages")]
    forum_messages: bool,
    #[serde(rename = "wikiPageAdded")]
    wiki_page_added: bool,
    #[serde(rename = "wikiPageUpdated")]
    wiki_page_updated: bool,
    #[serde(rename = "membershipAdded")]
    membership_added: bool,
    #[serde(rename = "membershipUpdated")]
    membership_updated: bool,
    #[serde(rename = "_links")]
    links: NotificationLinks,
}

#[derive(Debug, Serialize)]
struct UserPreferencesLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    user: HalLink,
    #[serde(rename = "updateImmediately")]
    update_immediately: HalLink,
}

#[derive(Debug, Serialize)]
struct UserPreferencesHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    #[serde(rename = "timeZone")]
    time_zone: String,
    #[serde(rename = "dateFormat")]
    date_format: Option<String>,
    #[serde(rename = "timeFormat")]
    time_format: Option<String>,
    #[serde(rename = "disableKeyboardShortcuts")]
    disable_keyboard_shortcuts: bool,
    #[serde(rename = "requireDoubleClickForInlineEdit")]
    require_double_click_for_inline_edit: bool,
    #[serde(rename = "warnOnLeavingUnsaved")]
    warn_on_leaving_unsaved: bool,
    #[serde(rename = "commentSortDescending")]
    comment_sort_descending: bool,
    #[serde(rename = "autoHidePopups")]
    auto_hide_popups: bool,
    #[serde(rename = "dailyReminders")]
    daily_reminders: DailyRemindersHal,
    #[serde(rename = "immediateReminders")]
    immediate_reminders: ImmediateRemindersHal,
    #[serde(rename = "pauseReminders")]
    pause_reminders: PauseRemindersHal,
    workdays: Vec<i64>,
    notifications: Vec<NotificationSettingHal>,
    #[serde(rename = "_links")]
    links: UserPreferencesLinks,
}

#[derive(Debug, Serialize)]
struct EmbeddedConfiguration {
    #[serde(rename = "userPreferences")]
    user_preferences: UserPreferencesHal,
}

#[derive(Debug, Serialize)]
struct ConfigurationLinks {
    #[serde(rename = "self")]
    self_link: HalLink,
    #[serde(rename = "userPreferences")]
    user_preferences: HalLink,
}

#[derive(Debug, Serialize)]
struct ConfigurationHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    #[serde(rename = "maximumAttachmentFileSize")]
    maximum_attachment_file_size: i64,
    #[serde(rename = "maximumAPIV3PageSize")]
    maximum_api_v3_page_size: i64,
    #[serde(rename = "perPageOptions")]
    per_page_options: Vec<i64>,
    #[serde(rename = "dateFormat")]
    date_format: Option<String>,
    #[serde(rename = "durationFormat")]
    duration_format: Option<String>,
    #[serde(rename = "timeFormat")]
    time_format: Option<String>,
    #[serde(rename = "userDefaultTimezone")]
    user_default_timezone: Option<String>,
    #[serde(rename = "startOfWeek")]
    start_of_week: Option<i64>,
    #[serde(rename = "hoursPerDay")]
    hours_per_day: i64,
    #[serde(rename = "daysPerMonth")]
    days_per_month: i64,
    #[serde(rename = "hostName")]
    host_name: String,
    #[serde(rename = "activeFeatureFlags")]
    active_feature_flags: Vec<String>,
    #[serde(rename = "availableFeatures")]
    available_features: Vec<String>,
    #[serde(rename = "triallingFeatures")]
    trialling_features: Vec<String>,
    #[serde(rename = "allowedLinkProtocols")]
    allowed_link_protocols: Vec<String>,
    #[serde(rename = "wikisAvailable")]
    wikis_available: bool,
    #[serde(
        rename = "enabledInternalComments",
        skip_serializing_if = "Option::is_none"
    )]
    enabled_internal_comments: Option<bool>,
    #[serde(rename = "_embedded", skip_serializing_if = "Option::is_none")]
    embedded: Option<EmbeddedConfiguration>,
    #[serde(rename = "_links")]
    links: ConfigurationLinks,
}

fn project_status_hal(code: &str, name: &str, api_root: &str) -> ProjectStatusHal {
    let href = format!("{api_root}/project_statuses/{code}");
    ProjectStatusHal {
        type_: "ProjectStatus",
        id: code.to_string(),
        name: name.to_string(),
        links: StatusLinks {
            self_link: HalLink {
                href,
                title: Some(name.to_string()),
                rel_type: None,
                method: None,
            },
        },
    }
}

fn user_preferences_hal(
    view: oprs_application::UserPreferencesView,
    api_root: &str,
) -> UserPreferencesHal {
    let prefs_user_id = view.user_id;
    let preferences_href = format!("{api_root}/users/{prefs_user_id}/preferences");
    let notifications: Vec<NotificationSettingHal> = view
        .notifications
        .into_iter()
        .map(|item| NotificationSettingHal {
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
            start_date: item.start_date,
            due_date: item.due_date,
            overdue: item.overdue,
            news_added: item.news_added,
            news_commented: item.news_commented,
            document_added: item.document_added,
            forum_messages: item.forum_messages,
            wiki_page_added: item.wiki_page_added,
            wiki_page_updated: item.wiki_page_updated,
            membership_added: item.membership_added,
            membership_updated: item.membership_updated,
            links: NotificationLinks {
                project: NullableLink {
                    href: item
                        .project_id
                        .map(|id| format!("{api_root}/projects/{id}")),
                    title: None,
                },
            },
        })
        .collect();
    UserPreferencesHal {
        type_: "UserPreferences",
        time_zone: view.time_zone,
        date_format: view.date_format,
        time_format: view.time_format,
        disable_keyboard_shortcuts: view.disable_keyboard_shortcuts,
        require_double_click_for_inline_edit: view.require_double_click_for_inline_edit,
        warn_on_leaving_unsaved: view.warn_on_leaving_unsaved,
        comment_sort_descending: view.comment_sort_descending,
        auto_hide_popups: view.auto_hide_popups,
        daily_reminders: DailyRemindersHal {
            enabled: view.daily_reminders.enabled,
            times: view.daily_reminders.times,
        },
        immediate_reminders: ImmediateRemindersHal {
            mentioned: view.immediate_reminders.mentioned,
            personal_reminder: view.immediate_reminders.personal_reminder,
        },
        pause_reminders: PauseRemindersHal {
            enabled: view.pause_reminders.enabled,
        },
        workdays: view.workdays,
        notifications,
        links: UserPreferencesLinks {
            self_link: HalLink::new(preferences_href.clone()),
            user: HalLink {
                href: format!("{api_root}/users/{prefs_user_id}"),
                title: Some(view.user_name),
                rel_type: None,
                method: None,
            },
            update_immediately: HalLink {
                href: preferences_href,
                title: None,
                rel_type: None,
                method: Some("patch".to_string()),
            },
        },
    }
}

fn configuration_hal(
    view: oprs_application::ConfigurationView,
    api_root: &str,
) -> ConfigurationHal {
    configuration_hal_from_parts(
        view,
        api_root,
        format!("{api_root}/configuration"),
        true,
        None,
    )
}

fn configuration_hal_from_parts(
    view: oprs_application::ConfigurationView,
    api_root: &str,
    self_href: String,
    embed_user_preferences: bool,
    enabled_internal_comments: Option<bool>,
) -> ConfigurationHal {
    let prefs_user_id = view.user_preferences.user_id;
    let embedded = embed_user_preferences.then(|| EmbeddedConfiguration {
        user_preferences: user_preferences_hal(view.user_preferences, api_root),
    });
    ConfigurationHal {
        type_: "Configuration",
        maximum_attachment_file_size: view.maximum_attachment_file_size,
        maximum_api_v3_page_size: view.maximum_api_v3_page_size,
        per_page_options: view.per_page_options,
        date_format: view.date_format,
        duration_format: view.duration_format,
        time_format: view.time_format,
        user_default_timezone: view.user_default_timezone,
        start_of_week: view.start_of_week,
        hours_per_day: view.hours_per_day,
        days_per_month: view.days_per_month,
        host_name: view.host_name,
        active_feature_flags: view.active_feature_flags,
        available_features: view.available_features,
        trialling_features: view.trialling_features,
        allowed_link_protocols: view.allowed_link_protocols,
        wikis_available: view.wikis_available,
        enabled_internal_comments,
        embedded,
        links: ConfigurationLinks {
            self_link: HalLink::new(self_href),
            user_preferences: HalLink::new(format!("{api_root}/users/{prefs_user_id}/preferences")),
        },
    }
}

fn root_hal(view: RootView, api_root: &str) -> RootHal {
    let link = |path: &str| HalLink::new(format!("{api_root}{path}"));
    let user = view.user.map(|(id, name)| HalLink {
        href: format!("{api_root}/users/{id}"),
        title: Some(name),
        rel_type: None,
        method: None,
    });
    RootHal {
        type_: "Root",
        instance_name: view.instance_name,
        core_version: view.core_version,
        links: RootLinks {
            self_link: HalLink::new(api_root.to_string()),
            configuration: link("/configuration"),
            memberships: view.memberships.then(|| link("/memberships")),
            priorities: link("/priorities"),
            relations: link("/relations"),
            statuses: link("/statuses"),
            time_entries: link("/time_entries"),
            types: link("/types"),
            user,
            user_preferences: link(&format!("/users/{}/preferences", view.user_id)),
            work_packages: link("/work_packages"),
        },
    }
}

fn user_hal(view: UserView, api_root: &str) -> UserHal {
    let user_href = format!("{api_root}/users/{}", view.id);
    let login = view.login.clone().unwrap_or_default();
    let memberships = view.memberships.then(|| HalLink {
        href: format!(
            "{api_root}/memberships?filters=%5B%7B%22principal%22%3A%7B%22operator%22%3A%22%3D%22%2C%22values%22%3A%5B%22{}%22%5D%7D%7D%5D",
            view.id
        ),
        title: Some("Memberships".to_string()),
        rel_type: None,
        method: None,
    });
    let show_user = view.show_user.then(|| HalLink {
        href: format!("/users/{}", view.id),
        title: None,
        rel_type: Some("text/html".to_string()),
        method: None,
    });
    let update_immediately = view.viewer_is_admin.then(|| HalLink {
        href: user_href.clone(),
        title: Some(format!("Update {login}")),
        rel_type: None,
        method: Some("patch".to_string()),
    });
    let lock = (view.viewer_is_admin && view.lockable).then(|| HalLink {
        href: format!("{user_href}/lock"),
        title: Some(format!("Set lock on {login}")),
        rel_type: None,
        method: Some("post".to_string()),
    });
    let unlock = (view.viewer_is_admin && view.activatable).then(|| HalLink {
        href: format!("{user_href}/lock"),
        title: Some(format!("Remove lock on {login}")),
        rel_type: None,
        method: Some("delete".to_string()),
    });
    UserHal {
        type_: "User",
        id: view.id,
        name: view.name.clone(),
        created_at: view.created_at,
        updated_at: view.updated_at,
        login: view.login,
        admin: view.admin,
        first_name: view.first_name,
        last_name: view.last_name,
        email: view.email,
        avatar: view.avatar,
        status: view.status,
        identity_url: view.identity_url,
        language: view.language,
        links: UserLinks {
            self_link: HalLink {
                href: user_href,
                title: Some(view.name),
                rel_type: None,
                method: None,
            },
            memberships,
            show_user,
            update_immediately,
            lock,
            unlock,
        },
    }
}

#[derive(Debug, Serialize)]
struct WrappedErrorHal<'a> {
    error: &'a str,
}

#[derive(Debug, Serialize)]
struct ErrorHal<'a> {
    #[serde(rename = "_type")]
    type_: &'static str,
    #[serde(rename = "errorIdentifier")]
    error_identifier: &'a str,
    message: &'a str,
    #[serde(rename = "_embedded", skip_serializing_if = "Option::is_none")]
    embedded: Option<ErrorEmbeddedHal<'a>>,
}

#[derive(Debug, Serialize)]
struct ErrorEmbeddedHal<'a> {
    errors: Vec<ErrorHalLeaf<'a>>,
}

#[derive(Debug, Serialize)]
struct ErrorHalLeaf<'a> {
    #[serde(rename = "_type")]
    type_: &'static str,
    #[serde(rename = "errorIdentifier")]
    error_identifier: &'a str,
    message: &'a str,
}

fn accepted_locales(headers: &HeaderMap) -> Vec<String> {
    let Some(raw) = headers
        .get(header::ACCEPT_LANGUAGE)
        .and_then(|value| value.to_str().ok())
    else {
        return Vec::new();
    };
    let mut items: Vec<(String, f32, usize)> = Vec::new();
    for (index, part) in raw.split(',').enumerate() {
        let mut segments = part.trim().split(';');
        let tag = segments.next().unwrap_or("").trim();
        if tag.is_empty() {
            continue;
        }
        let mut quality = 1.0f32;
        for segment in segments {
            let segment = segment.trim();
            if let Some(value) = segment.strip_prefix("q=") {
                if let Ok(parsed) = value.trim().parse::<f32>() {
                    quality = parsed;
                }
            }
        }
        items.push((tag.to_string(), quality, index));
    }
    items.sort_by(|left, right| {
        right
            .1
            .partial_cmp(&left.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(left.2.cmp(&right.2))
    });
    items.into_iter().map(|(tag, _, _)| tag).collect()
}

fn normalize_locale(tag: &str) -> Option<&'static str> {
    let lowered = tag.trim().to_ascii_lowercase();
    if lowered == "en" || lowered.starts_with("en-") {
        Some("en")
    } else if lowered == "de" || lowered.starts_with("de-") {
        Some("de")
    } else if lowered == "zh" || lowered.starts_with("zh-") {
        Some("zh-CN")
    } else {
        None
    }
}

fn resolve_locale(user: Option<&UserRecord>, headers: &HeaderMap, config: &WebConfig) -> String {
    if let Some(user) = user {
        if user.logged_in() {
            if let Some(language) = user
                .language
                .as_deref()
                .filter(|value| !value.trim().is_empty())
            {
                // User preference has priority even when outside the embedded catalog.
                return normalize_locale(language)
                    .map(str::to_string)
                    .unwrap_or_else(|| language.trim().to_string());
            }
        }
    }
    if let Some(tag) = accepted_locales(headers).into_iter().next() {
        return normalize_locale(&tag)
            .map(str::to_string)
            .unwrap_or(tag.trim().to_string());
    }
    normalize_locale(&config.default_language)
        .unwrap_or("en")
        .to_string()
}

fn with_common_headers(
    mut builder: axum::http::response::Builder,
    cache_control: &'static str,
    include_service_desc: bool,
) -> axum::http::response::Builder {
    builder = builder
        .header(header::CONTENT_TYPE, HAL_CONTENT_TYPE)
        .header(header::CACHE_CONTROL, cache_control)
        .header(header::VARY, VARY_VALUE)
        .header("x-content-type-options", "nosniff")
        .header("x-frame-options", "SAMEORIGIN")
        .header("content-security-policy", BASELINE_CSP);
    if include_service_desc {
        builder = builder.header(header::LINK, SERVICE_DESC_LINK);
    }
    builder
}

fn json_response<T: Serialize>(
    status: StatusCode,
    payload: &T,
    cache_control: &'static str,
) -> Response {
    json_response_with_service_desc(status, payload, cache_control, true)
}

fn json_response_with_service_desc<T: Serialize>(
    status: StatusCode,
    payload: &T,
    cache_control: &'static str,
    include_service_desc: bool,
) -> Response {
    let body = serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_string());
    let builder = with_common_headers(
        Response::builder().status(status),
        cache_control,
        include_service_desc,
    );
    builder
        .body(Body::from(body))
        .unwrap_or_else(|_| Response::new(Body::empty()))
}

fn raw_json_response(
    body: String,
    cache_control: &'static str,
    include_service_desc: bool,
) -> Response {
    let builder = with_common_headers(
        Response::builder().status(StatusCode::OK),
        cache_control,
        include_service_desc,
    );
    builder
        .body(Body::from(body))
        .unwrap_or_else(|_| Response::new(Body::empty()))
}

fn ruby_json_spaces(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + input.len() / 8);
    let mut in_string = false;
    let mut escaped = false;
    for ch in input.chars() {
        out.push(ch);
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
        } else if ch == '"' {
            in_string = true;
        } else if ch == ':' || ch == ',' {
            out.push(' ');
        }
    }
    out
}

fn spaced_json_response<T: Serialize>(
    status: StatusCode,
    payload: &T,
    cache_control: &'static str,
) -> Response {
    let compact = serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_string());
    let body = ruby_json_spaces(&compact);
    let builder = with_common_headers(Response::builder().status(status), cache_control, true);
    builder
        .body(Body::from(body))
        .unwrap_or_else(|_| Response::new(Body::empty()))
}

fn error_response(
    config: &WebConfig,
    error: &ApiError,
    locale: &str,
    invalid_auth: Option<AuthFailure>,
) -> Response {
    error_response_with_service_desc(config, error, locale, invalid_auth, None)
}

fn error_response_without_service_desc(
    config: &WebConfig,
    error: &ApiError,
    locale: &str,
) -> Response {
    error_response_with_service_desc(config, error, locale, None, Some(false))
}

fn error_response_with_service_desc(
    config: &WebConfig,
    error: &ApiError,
    locale: &str,
    invalid_auth: Option<AuthFailure>,
    force_include_service_desc: Option<bool>,
) -> Response {
    let status =
        StatusCode::from_u16(error.status_code()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let embedded = if error.errors().is_empty() {
        None
    } else {
        Some(ErrorEmbeddedHal {
            errors: error
                .errors()
                .iter()
                .map(|nested| ErrorHalLeaf {
                    type_: "Error",
                    error_identifier: nested.identifier(),
                    message: nested.localized_message(locale),
                })
                .collect(),
        })
    };
    let payload = ErrorHal {
        type_: "Error",
        error_identifier: error.identifier(),
        message: error.localized_message(locale),
        embedded,
    };
    let body = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
    let include_service_desc = error.kind() != ApiErrorKind::InvalidCredentials
        && force_include_service_desc.unwrap_or(true);
    let mut builder = with_common_headers(
        Response::builder().status(status),
        ERROR_CACHE_CONTROL,
        include_service_desc,
    );
    match error.kind() {
        ApiErrorKind::Unauthenticated => {
            let value = format!(
                "Bearer realm=\"OpenProject API\", resource_metadata=\"{}/.well-known/oauth-protected-resource\", scope=\"api_v3\"",
                config.base_url()
            );
            if let Ok(header_value) = HeaderValue::from_str(&value) {
                builder = builder.header(header::WWW_AUTHENTICATE, header_value);
            }
        }
        ApiErrorKind::InvalidCredentials => match invalid_auth {
            Some(AuthFailure::Bearer { description }) => {
                let mut value = format!(
                    "Bearer realm=\"OpenProject API\", resource_metadata=\"{}/.well-known/oauth-protected-resource\", scope=\"api_v3\", error=\"invalid_token\"",
                    config.base_url()
                );
                if let Some(description) = description {
                    value.push_str(&format!(", error_description=\"{description}\""));
                }
                if let Ok(header_value) = HeaderValue::from_str(&value) {
                    builder = builder.header(header::WWW_AUTHENTICATE, header_value);
                }
            }
            _ => {
                builder =
                    builder.header(header::WWW_AUTHENTICATE, "Basic realm=\"OpenProject API\"");
            }
        },
        _ => {}
    }
    builder
        .body(Body::from(body))
        .unwrap_or_else(|_| Response::new(Body::empty()))
}

fn session_expired_response(config: &WebConfig) -> Response {
    let mut builder = Response::builder()
        .status(StatusCode::UNAUTHORIZED)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::CACHE_CONTROL, ERROR_CACHE_CONTROL)
        .header(header::VARY, VARY_VALUE)
        .header("x-content-type-options", "nosniff")
        .header("x-frame-options", "SAMEORIGIN")
        .header("content-security-policy", BASELINE_CSP);
    let value = format!(
        "Bearer realm=\"OpenProject API\", resource_metadata=\"{}/.well-known/oauth-protected-resource\", scope=\"api_v3\"",
        config.base_url()
    );
    if let Ok(header_value) = HeaderValue::from_str(&value) {
        builder = builder.header(header::WWW_AUTHENTICATE, header_value);
    }
    builder
        .body(Body::from("unauthorized"))
        .unwrap_or_else(|_| Response::new(Body::empty()))
}

async fn resolve_auth(headers: &HeaderMap, state: &AppState) -> ResolvedAuth {
    if let Some(value) = headers.get("x-oprs-test-user") {
        if state.config.enable_test_identity {
            let Ok(login) = value.to_str() else {
                return ResolvedAuth::Invalid(AuthFailure::Basic);
            };
            return match state.service.user_by_login(login).await {
                Ok(Some(user)) => ResolvedAuth::User(user),
                Ok(None) => ResolvedAuth::Invalid(AuthFailure::Basic),
                Err(_) => ResolvedAuth::Error,
            };
        }
    }

    if let Some(value) = headers.get(header::AUTHORIZATION) {
        let Ok(raw) = value.to_str() else {
            return ResolvedAuth::Missing;
        };
        let Some((scheme, rest)) = raw.trim().split_once(' ') else {
            return ResolvedAuth::Missing;
        };
        match scheme.to_ascii_lowercase().as_str() {
            "basic" => {
                let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(rest.trim())
                else {
                    return ResolvedAuth::Missing;
                };
                let Ok(pair) = String::from_utf8(decoded) else {
                    return ResolvedAuth::Missing;
                };
                let Some((username, token)) = pair.split_once(':') else {
                    return ResolvedAuth::Missing;
                };
                if username != "apikey" {
                    return ResolvedAuth::Invalid(AuthFailure::Basic);
                }
                match state.auth.authenticate_api_token(token).await {
                    Ok(TokenAuthOutcome::Authenticated(user)) => ResolvedAuth::User(user),
                    Ok(_) => ResolvedAuth::Invalid(AuthFailure::Basic),
                    Err(_) => ResolvedAuth::Error,
                }
            }
            "bearer" => {
                let token = rest.trim();
                if token.is_empty() {
                    return ResolvedAuth::Missing;
                }
                match state.auth.authenticate_api_token(token).await {
                    Ok(TokenAuthOutcome::Authenticated(user)) => ResolvedAuth::User(user),
                    Ok(TokenAuthOutcome::UnknownUser) => {
                        ResolvedAuth::Invalid(AuthFailure::Bearer {
                            description: Some("The user identified by the token is not known"),
                        })
                    }
                    Ok(TokenAuthOutcome::InactiveUser) => {
                        ResolvedAuth::Invalid(AuthFailure::Bearer {
                            description: Some("The user account is locked"),
                        })
                    }
                    Ok(TokenAuthOutcome::InvalidToken) => {
                        ResolvedAuth::Invalid(AuthFailure::Bearer { description: None })
                    }
                    Err(_) => ResolvedAuth::Error,
                }
            }
            _ => ResolvedAuth::Missing,
        }
    } else {
        let cookie_header = headers
            .get(header::COOKIE)
            .and_then(|value| value.to_str().ok());
        match state.auth.authenticate_session_cookie(cookie_header).await {
            Ok(SessionAuthOutcome::Authenticated(user)) => ResolvedAuth::User(user),
            Ok(SessionAuthOutcome::Expired) => ResolvedAuth::SessionExpired,
            Ok(SessionAuthOutcome::UnknownUser) => ResolvedAuth::SessionNotFound,
            Ok(SessionAuthOutcome::Missing) => {
                if state.config.login_required {
                    ResolvedAuth::Missing
                } else {
                    match state.service.anonymous_user().await {
                        Ok(Some(user)) => ResolvedAuth::User(user),
                        _ => ResolvedAuth::Missing,
                    }
                }
            }
            Err(_) => ResolvedAuth::Error,
        }
    }
}

async fn list_statuses(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let user = match resolve_auth(&headers, &state).await {
        ResolvedAuth::User(user) => user,
        ResolvedAuth::Missing => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(&state.config, &ApiError::unauthenticated(), &locale, None);
        }
        ResolvedAuth::Invalid(scheme) => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(
                &state.config,
                &ApiError::invalid_credentials(),
                &locale,
                Some(scheme),
            );
        }
        ResolvedAuth::SessionExpired => {
            return session_expired_response(&state.config);
        }
        ResolvedAuth::SessionNotFound => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(&state.config, &ApiError::not_found(), &locale, None);
        }
        ResolvedAuth::Error => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(&state.config, &ApiError::internal(), &locale, None);
        }
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);

    match state.service.list_statuses(&user).await {
        Ok(views) => {
            let api_root = state.config.api_v3_root();
            let elements: Vec<StatusHal> = views
                .into_iter()
                .map(|view| StatusHal::from_view(view, &api_root))
                .collect();
            let total = elements.len();
            let payload = StatusCollectionHal {
                type_: "Collection",
                total,
                count: total,
                embedded: EmbeddedStatuses { elements },
                links: CollectionLinks {
                    self_link: HalLink {
                        href: format!("{api_root}/statuses"),
                        title: None,
                        rel_type: None,
                        method: None,
                    },
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn get_status(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match resolve_auth(&headers, &state).await {
        ResolvedAuth::User(user) => user,
        ResolvedAuth::Missing => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(&state.config, &ApiError::unauthenticated(), &locale, None);
        }
        ResolvedAuth::Invalid(scheme) => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(
                &state.config,
                &ApiError::invalid_credentials(),
                &locale,
                Some(scheme),
            );
        }
        ResolvedAuth::SessionExpired => {
            return session_expired_response(&state.config);
        }
        ResolvedAuth::SessionNotFound => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(&state.config, &ApiError::not_found(), &locale, None);
        }
        ResolvedAuth::Error => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(&state.config, &ApiError::internal(), &locale, None);
        }
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);

    let Ok(id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };

    match state.service.get_status(&user, id).await {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let payload = StatusHal::from_view(view, &api_root);
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn fallback(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let locale = resolve_locale(None, &headers, &state.config);
    match resolve_auth(&headers, &state).await {
        ResolvedAuth::User(user) => {
            let locale = resolve_locale(Some(&user), &headers, &state.config);
            error_response(&state.config, &ApiError::not_found(), &locale, None)
        }
        ResolvedAuth::Missing => {
            error_response(&state.config, &ApiError::unauthenticated(), &locale, None)
        }
        ResolvedAuth::Invalid(scheme) => error_response(
            &state.config,
            &ApiError::invalid_credentials(),
            &locale,
            Some(scheme),
        ),
        ResolvedAuth::SessionExpired => session_expired_response(&state.config),
        ResolvedAuth::SessionNotFound => {
            error_response(&state.config, &ApiError::not_found(), &locale, None)
        }
        ResolvedAuth::Error => error_response(&state.config, &ApiError::internal(), &locale, None),
    }
}

fn html_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

fn random_token() -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

fn cookie_from_headers(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(|header| extract_cookie(header, name))
}

fn html_response(status: StatusCode, body: String, set_cookies: &[String]) -> Response {
    let mut builder = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::VARY, VARY_VALUE)
        .header("x-content-type-options", "nosniff")
        .header("x-frame-options", "SAMEORIGIN")
        .header("content-security-policy", BASELINE_CSP);
    for cookie in set_cookies {
        builder = builder.header(header::SET_COOKIE, cookie);
    }
    builder
        .body(Body::from(body))
        .unwrap_or_else(|_| Response::new(Body::empty()))
}

fn login_page_html(url_root: &str, csrf: &str, error: Option<&str>) -> String {
    let action = format!("{url_root}/login");
    let error_html = error
        .map(|message| format!("<p class=\"error\">{}</p>", html_escape(message)))
        .unwrap_or_default();
    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Sign in | OpenProject</title></head><body><main><h1>OpenProject</h1>{error_html}<form action=\"{}\" method=\"post\" accept-charset=\"UTF-8\"><input type=\"hidden\" name=\"authenticity_token\" value=\"{}\"><p><label for=\"username\">Username</label><input id=\"username\" name=\"username\" autocomplete=\"username\" required autofocus></p><p><label for=\"password\">Password</label><input id=\"password\" name=\"password\" type=\"password\" autocomplete=\"current-password\" required></p><button type=\"submit\" name=\"login\" value=\"Sign in\">Sign in</button></form></main></body></html>",
        html_escape(&action),
        html_escape(csrf)
    )
}

fn home_page_html(url_root: &str, user: &UserRecord) -> String {
    let username = user.login.clone().unwrap_or_default();
    let logout = format!("{url_root}/logout");
    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>OpenProject</title></head><body><main><h1>OpenProject</h1><p class=\"user\">Signed in as {}</p><p><a href=\"{}/\">Home</a> <a href=\"{}\">Sign out</a></p></main></body></html>",
        html_escape(&username),
        html_escape(url_root),
        html_escape(&logout)
    )
}

fn login_error_page(state: &AppState, message: &str) -> Response {
    let csrf = random_token();
    let html = login_page_html(&state.config.url_root, &csrf, Some(message));
    let cookie = format!("{SESSION_CSRF_COOKIE}={csrf}; Path=/; SameSite=Lax");
    html_response(StatusCode::UNPROCESSABLE_ENTITY, html, &[cookie])
}

fn redirect_to(location: &str, set_cookies: &[String]) -> Response {
    let mut builder = Response::builder()
        .status(StatusCode::FOUND)
        .header(header::LOCATION, location)
        .header(header::CACHE_CONTROL, "no-store");
    for cookie in set_cookies {
        builder = builder.header(header::SET_COOKIE, cookie);
    }
    builder
        .body(Body::from(""))
        .unwrap_or_else(|_| Response::new(Body::empty()))
}

async fn login_get(State(state): State<AppState>) -> Response {
    let csrf = random_token();
    let html = login_page_html(&state.config.url_root, &csrf, None);
    let cookie = format!("{SESSION_CSRF_COOKIE}={csrf}; Path=/; SameSite=Lax");
    html_response(StatusCode::OK, html, &[cookie])
}

async fn login_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let csrf_cookie = cookie_from_headers(&headers, SESSION_CSRF_COOKIE);
    let token = form
        .get("authenticity_token")
        .map(String::as_str)
        .unwrap_or("");
    let csrf_valid =
        matches!(csrf_cookie.as_deref(), Some(value) if !value.is_empty() && value == token);
    if !csrf_valid {
        return login_error_page(&state, "Invalid authenticity token.");
    }
    let username = form
        .get("username")
        .map(String::as_str)
        .unwrap_or("")
        .trim();
    let password = form.get("password").map(String::as_str).unwrap_or("");
    match state.auth.login(username, password).await {
        Ok(LoginOutcome::Success { cookie_value, .. }) => {
            let location = if state.config.url_root.is_empty() {
                "/".to_string()
            } else {
                format!("{}/", state.config.url_root)
            };
            let cookie =
                format!("_open_project_session={cookie_value}; Path=/; HttpOnly; SameSite=Lax");
            redirect_to(&location, &[cookie])
        }
        Ok(LoginOutcome::InvalidCredentials) => {
            login_error_page(&state, "Invalid user name or password.")
        }
        Ok(LoginOutcome::PasswordChangeRequired) => {
            login_error_page(&state, "A new password is required.")
        }
        Ok(LoginOutcome::InactiveAccount) => {
            login_error_page(&state, "Your account is not active.")
        }
        Err(_) => html_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "<!DOCTYPE html><html><body><h1>Internal error</h1></body></html>".to_string(),
            &[],
        ),
    }
}

async fn logout_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let cookie_header = headers
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok());
    if state.auth.logout_from_header(cookie_header).await.is_err() {
        return html_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "<!DOCTYPE html><html><body><h1>Internal error</h1></body></html>".to_string(),
            &[],
        );
    }
    let location = format!("{}/login", state.config.url_root);
    let cookies = [
        "_open_project_session=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax".to_string(),
        format!("{SESSION_CSRF_COOKIE}=; Path=/; Max-Age=0; SameSite=Lax"),
    ];
    redirect_to(&location, &cookies)
}

async fn home_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    match resolve_auth(&headers, &state).await {
        ResolvedAuth::User(user) => html_response(
            StatusCode::OK,
            home_page_html(&state.config.url_root, &user),
            &[],
        ),
        ResolvedAuth::Missing | ResolvedAuth::SessionExpired | ResolvedAuth::SessionNotFound => {
            let location = format!("{}/login", state.config.url_root);
            redirect_to(&location, &[])
        }
        ResolvedAuth::Invalid(_) => {
            error_response(&state.config, &ApiError::invalid_credentials(), "en", None)
        }
        ResolvedAuth::Error => error_response(&state.config, &ApiError::internal(), "en", None),
    }
}

async fn api_root_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let user = match resolve_auth(&headers, &state).await {
        ResolvedAuth::User(user) => user,
        ResolvedAuth::Missing => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(&state.config, &ApiError::unauthenticated(), &locale, None);
        }
        ResolvedAuth::Invalid(scheme) => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(
                &state.config,
                &ApiError::invalid_credentials(),
                &locale,
                Some(scheme),
            );
        }
        ResolvedAuth::SessionExpired => return session_expired_response(&state.config),
        ResolvedAuth::SessionNotFound => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(&state.config, &ApiError::not_found(), &locale, None);
        }
        ResolvedAuth::Error => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(&state.config, &ApiError::internal(), &locale, None);
        }
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.root_view(&user).await {
        Ok(view) => {
            let payload = root_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn users_me_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let user = match resolve_auth(&headers, &state).await {
        ResolvedAuth::User(user) => user,
        ResolvedAuth::Missing => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(&state.config, &ApiError::unauthenticated(), &locale, None);
        }
        ResolvedAuth::Invalid(scheme) => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(
                &state.config,
                &ApiError::invalid_credentials(),
                &locale,
                Some(scheme),
            );
        }
        ResolvedAuth::SessionExpired => return session_expired_response(&state.config),
        ResolvedAuth::SessionNotFound => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(&state.config, &ApiError::not_found(), &locale, None);
        }
        ResolvedAuth::Error => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(&state.config, &ApiError::internal(), &locale, None);
        }
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.me_view(&user).await {
        Ok(view) => {
            let payload = user_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn require_authenticated_user(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<UserRecord, Response> {
    require_authenticated_user_with_service_desc(state, headers, true).await
}

async fn require_authenticated_user_without_service_desc(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<UserRecord, Response> {
    require_authenticated_user_with_service_desc(state, headers, false).await
}

async fn require_authenticated_user_with_service_desc(
    state: &AppState,
    headers: &HeaderMap,
    include_service_desc: bool,
) -> Result<UserRecord, Response> {
    match resolve_auth(headers, state).await {
        ResolvedAuth::User(user) => Ok(user),
        ResolvedAuth::Missing => {
            let locale = resolve_locale(None, headers, &state.config);
            Err(error_response_with_service_desc(
                &state.config,
                &ApiError::unauthenticated(),
                &locale,
                None,
                Some(include_service_desc),
            ))
        }
        ResolvedAuth::Invalid(scheme) => {
            let locale = resolve_locale(None, headers, &state.config);
            Err(error_response_with_service_desc(
                &state.config,
                &ApiError::invalid_credentials(),
                &locale,
                Some(scheme),
                Some(include_service_desc),
            ))
        }
        ResolvedAuth::SessionExpired => Err(session_expired_response(&state.config)),
        ResolvedAuth::SessionNotFound => {
            let locale = resolve_locale(None, headers, &state.config);
            Err(error_response_with_service_desc(
                &state.config,
                &ApiError::not_found(),
                &locale,
                None,
                Some(include_service_desc),
            ))
        }
        ResolvedAuth::Error => {
            let locale = resolve_locale(None, headers, &state.config);
            Err(error_response_with_service_desc(
                &state.config,
                &ApiError::internal(),
                &locale,
                None,
                Some(include_service_desc),
            ))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpenApiDocKind {
    Json,
    Yaml,
}

fn openapi_etag(body: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(body.as_bytes());
    let digest = hasher.finalize();
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("W/\"{}\"", &hex[..32])
}

#[allow(clippy::too_many_arguments)]
fn openapi_headers_builder(
    status: StatusCode,
    cache_control: &'static str,
    content_type: Option<&'static str>,
    include_service_desc: bool,
    etag: Option<&str>,
    include_csp: bool,
) -> axum::http::response::Builder {
    let mut builder = Response::builder()
        .status(status)
        .header(header::CACHE_CONTROL, cache_control)
        .header(header::VARY, VARY_VALUE)
        .header("x-content-type-options", "nosniff")
        .header("x-frame-options", "SAMEORIGIN");
    if include_csp {
        builder = builder.header("content-security-policy", BASELINE_CSP);
    }
    if let Some(content_type) = content_type {
        builder = builder.header(header::CONTENT_TYPE, content_type);
    }
    if include_service_desc {
        builder = builder.header(header::LINK, SERVICE_DESC_LINK);
    }
    if let Some(etag) = etag {
        builder = builder.header(header::ETAG, etag);
    }
    builder
}

fn openapi_wrapped_error_response(
    config: &WebConfig,
    headers: &HeaderMap,
    error: &ApiError,
    invalid_auth: Option<&AuthFailure>,
    include_service_desc: bool,
) -> Response {
    let locale = resolve_locale(None, headers, config);
    let inner = serde_json::to_string(&ErrorHal {
        type_: "Error",
        error_identifier: error.identifier(),
        message: error.localized_message(&locale),
        embedded: None,
    })
    .unwrap_or_else(|_| "{}".to_string());
    let body = serde_json::to_string(&WrappedErrorHal { error: &inner })
        .unwrap_or_else(|_| "{\"error\":\"\"}".to_string());
    let (content_type, is_invalid) = if invalid_auth.is_some() {
        ("application/json; charset=utf-8", true)
    } else {
        ("application/hal+json; charset=utf-8", false)
    };
    let mut builder = openapi_headers_builder(
        StatusCode::UNAUTHORIZED,
        ERROR_CACHE_CONTROL,
        Some(content_type),
        include_service_desc,
        None,
        true,
    );
    if is_invalid {
        match invalid_auth {
            Some(AuthFailure::Bearer { description }) => {
                let mut value = format!(
                    "Bearer realm=\"OpenProject API\", resource_metadata=\"{}/.well-known/oauth-protected-resource\", scope=\"api_v3\", error=\"invalid_token\"",
                    config.base_url()
                );
                if let Some(description) = description {
                    value.push_str(&format!(", error_description=\"{description}\""));
                }
                if let Ok(header_value) = HeaderValue::from_str(&value) {
                    builder = builder.header(header::WWW_AUTHENTICATE, header_value);
                }
            }
            _ => {
                builder =
                    builder.header(header::WWW_AUTHENTICATE, "Basic realm=\"OpenProject API\"");
            }
        }
    } else {
        let value = format!(
            "Bearer realm=\"OpenProject API\", resource_metadata=\"{}/.well-known/oauth-protected-resource\", scope=\"api_v3\"",
            config.base_url()
        );
        if let Ok(header_value) = HeaderValue::from_str(&value) {
            builder = builder.header(header::WWW_AUTHENTICATE, header_value);
        }
    }
    builder
        .body(Body::from(body))
        .unwrap_or_else(|_| Response::new(Body::empty()))
}

async fn authorize_openapi_json(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<UserRecord, Response> {
    match resolve_auth(headers, state).await {
        ResolvedAuth::User(user) => Ok(user),
        ResolvedAuth::Missing => Err(openapi_wrapped_error_response(
            &state.config,
            headers,
            &ApiError::unauthenticated(),
            None,
            true,
        )),
        ResolvedAuth::Invalid(scheme) => Err(openapi_wrapped_error_response(
            &state.config,
            headers,
            &ApiError::invalid_credentials(),
            Some(&scheme),
            false,
        )),
        ResolvedAuth::SessionExpired => Err(session_expired_response(&state.config)),
        ResolvedAuth::SessionNotFound => Err(error_response(
            &state.config,
            &ApiError::not_found(),
            &resolve_locale(None, headers, &state.config),
            None,
        )),
        ResolvedAuth::Error => Err(error_response(
            &state.config,
            &ApiError::internal(),
            &resolve_locale(None, headers, &state.config),
            None,
        )),
    }
}

async fn openapi_spec_response(
    state: &AppState,
    headers: &HeaderMap,
    kind: OpenApiDocKind,
) -> Response {
    if kind == OpenApiDocKind::Yaml {
        if let Err(response) = require_authenticated_user(state, headers).await {
            return response;
        }
    } else if let Err(response) = authorize_openapi_json(state, headers).await {
        return response;
    }
    let base_url = format!("{}/", state.config.base_url());
    let (body, content_type) = match kind {
        OpenApiDocKind::Json => {
            let mut body = OPENAPI_V3_JSON.to_string();
            let old = format!("\"url\":\"{OPENAPI_FIXTURE_URL}\"");
            let replacement = format!(
                "\"url\":{}",
                serde_json::to_string(&base_url).unwrap_or_else(|_| format!("\"{base_url}\""))
            );
            if let Some(position) = body.find(&old) {
                body.replace_range(position..position + old.len(), &replacement);
            }
            (body, "application/json; charset=utf-8")
        }
        OpenApiDocKind::Yaml => {
            let mut body = OPENAPI_V3_YAML.to_string();
            let old = format!("  url: {OPENAPI_FIXTURE_URL}\n");
            let new = format!("  url: {base_url}\n");
            if let Some(position) = body.find(&old) {
                body.replace_range(position..position + old.len(), &new);
            }
            (body, "text/vnd.yaml")
        }
    };
    let etag = openapi_etag(&body);
    if let Some(if_none_match) = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
    {
        if if_none_match.split(',').any(|part| part.trim() == etag) {
            return openapi_headers_builder(
                StatusCode::NOT_MODIFIED,
                SUCCESS_CACHE_CONTROL,
                None,
                true,
                Some(&etag),
                false,
            )
            .body(Body::empty())
            .unwrap_or_else(|_| Response::new(Body::empty()));
        }
    }
    openapi_headers_builder(
        StatusCode::OK,
        SUCCESS_CACHE_CONTROL,
        Some(content_type),
        true,
        Some(&etag),
        true,
    )
    .body(Body::from(body))
    .unwrap_or_else(|_| Response::new(Body::empty()))
}

async fn openapi_json_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    openapi_spec_response(&state, &headers, OpenApiDocKind::Json).await
}

async fn spec_json_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    openapi_spec_response(&state, &headers, OpenApiDocKind::Json).await
}

async fn spec_yaml_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    openapi_spec_response(&state, &headers, OpenApiDocKind::Yaml).await
}

async fn project_status_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match oprs_application::project_status_by_code(&id) {
        Some((code, name)) => {
            let payload = project_status_hal(code, name, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        None => error_response(&state.config, &ApiError::not_found(), &locale, None),
    }
}

async fn project_configuration_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .project_configuration_view(&user, &id, &state.config.host_name)
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let self_href = format!("{api_root}/projects/{}/configuration", view.project_id);
            let payload = configuration_hal_from_parts(
                view.configuration,
                &api_root,
                self_href,
                false,
                Some(view.enabled_internal_comments),
            );
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn config_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let user = match resolve_auth(&headers, &state).await {
        ResolvedAuth::User(user) => user,
        ResolvedAuth::Missing => match state.service.anonymous_user().await {
            Ok(Some(user)) => user,
            _ => {
                let locale = resolve_locale(None, &headers, &state.config);
                return error_response(&state.config, &ApiError::unauthenticated(), &locale, None);
            }
        },
        ResolvedAuth::Invalid(scheme) => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(
                &state.config,
                &ApiError::invalid_credentials(),
                &locale,
                Some(scheme),
            );
        }
        ResolvedAuth::SessionExpired => return session_expired_response(&state.config),
        ResolvedAuth::SessionNotFound => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(&state.config, &ApiError::not_found(), &locale, None);
        }
        ResolvedAuth::Error => {
            let locale = resolve_locale(None, &headers, &state.config);
            return error_response(&state.config, &ApiError::internal(), &locale, None);
        }
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .configuration_view(&user, &state.config.host_name)
        .await
    {
        Ok(view) => {
            let payload = configuration_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn project_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.project_detail_view(&user, &id).await {
        Ok(view) => {
            let payload = project_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn user_preferences_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.user_preferences_view(&user, &id).await {
        Ok(view) => {
            let payload = user_preferences_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

#[derive(Debug, Deserialize, Default)]
struct NonWorkingTimesQuery {
    year: Option<String>,
}

async fn user_working_hours_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.user_working_hours_view(&user, &id).await {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let UserWorkingHoursView {
                user_id,
                user_name,
                elements,
            } = view;
            let mapped: Vec<UserWorkingHoursHal> = elements
                .into_iter()
                .map(|record| user_working_hours_hal(record, &user_name, &api_root))
                .collect();
            let count = mapped.len();
            let payload = UserWorkingHoursCollectionHal {
                type_: "Collection",
                total: count,
                count,
                embedded: EmbeddedUserWorkingHours { elements: mapped },
                links: CollectionLinks {
                    self_link: HalLink::new(format!("{api_root}/users/{user_id}/working_hours")),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn user_non_working_times_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<NonWorkingTimesQuery>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let year = match query.year {
        None => None,
        Some(value) if value.is_empty() => None,
        Some(value) => match value.parse::<i32>() {
            Ok(parsed) => Some(parsed),
            Err(_) => {
                return error_response(
                    &state.config,
                    &ApiError::bad_request("Bad request: year is invalid"),
                    &locale,
                    None,
                );
            }
        },
    };
    match state
        .service
        .user_non_working_times_view(&user, &id, year)
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let UserNonWorkingTimesView {
                user_id,
                user_name,
                elements,
            } = view;
            let mapped: Vec<UserNonWorkingTimeHal> = elements
                .into_iter()
                .map(|record| user_non_working_time_hal(record, &user_name, &api_root))
                .collect();
            let count = mapped.len();
            let payload = UserNonWorkingTimesCollectionHal {
                type_: "Collection",
                total: count,
                count,
                embedded: EmbeddedUserNonWorkingTimes { elements: mapped },
                links: CollectionLinks {
                    self_link: HalLink::new(format!(
                        "{api_root}/users/{user_id}/non_working_times"
                    )),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn user_working_hours_record_get(
    State(state): State<AppState>,
    Path((id, record_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_record_id) = record_id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state
        .service
        .user_working_hours_record_view(&user, &id, parsed_record_id)
        .await
    {
        Ok(view) => {
            let UserWorkingHoursView {
                user_name,
                elements,
                ..
            } = view;
            let Some(record) = elements.into_iter().next() else {
                return error_response(&state.config, &ApiError::not_found(), &locale, None);
            };
            let payload = user_working_hours_hal(record, &user_name, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn user_non_working_time_record_get(
    State(state): State<AppState>,
    Path((id, record_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_record_id) = record_id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state
        .service
        .user_non_working_time_record_view(&user, &id, parsed_record_id)
        .await
    {
        Ok(view) => {
            let UserNonWorkingTimesView {
                user_name,
                elements,
                ..
            } = view;
            let Some(record) = elements.into_iter().next() else {
                return error_response(&state.config, &ApiError::not_found(), &locale, None);
            };
            let payload =
                user_non_working_time_hal(record, &user_name, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn days_detail_get(
    State(state): State<AppState>,
    Path(date): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.day_detail_view(&user, &date).await {
        Ok(record) => {
            let payload = day_hal(record, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn capability_global_context_get(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Response {
    let _user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let payload = CapabilityContextHal {
        type_: "CapabilityContext",
        id: "global",
        links: CapabilityContextLinks {
            self_link: HalLink::new(format!(
                "{}/capabilities/contexts/global",
                state.config.api_v3_root()
            )),
        },
    };
    json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
}

async fn ai_text_actions_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let _user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let payload = EmptyCollectionHal {
        type_: "Collection",
        total: 0,
        count: 0,
        embedded: EmptyEmbeddedElements {
            elements: Vec::new(),
        },
        links: CollectionLinks {
            self_link: HalLink::new(format!("{}/ai_text_actions", state.config.api_v3_root())),
        },
    };
    json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
}

async fn authenticated_not_found_get(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    error_response(&state.config, &ApiError::not_found(), &locale, None)
}

#[derive(Debug, Deserialize, Default)]
struct ProjectAiTextActionsQuery {
    #[serde(rename = "typeId")]
    type_id: Option<String>,
}

async fn work_package_ai_text_actions_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .work_package_ai_text_actions_view(&user, &id)
        .await
    {
        Ok(view) => {
            let payload = EmptyCollectionHal {
                type_: "Collection",
                total: 0,
                count: 0,
                embedded: EmptyEmbeddedElements {
                    elements: Vec::new(),
                },
                links: CollectionLinks {
                    self_link: HalLink::new(format!(
                        "{}/work_packages/{}/ai_text_actions",
                        state.config.api_v3_root(),
                        view.work_package_id
                    )),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn project_ai_text_actions_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ProjectAiTextActionsQuery>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let type_id = match query.type_id.as_deref() {
        None | Some("") => {
            return error_response(
                &state.config,
                &ApiError::bad_request("Bad request: typeId is missing"),
                &locale,
                None,
            );
        }
        Some(raw) => match raw.parse::<i64>() {
            Ok(value) => value,
            Err(_) => {
                return error_response(
                    &state.config,
                    &ApiError::bad_request("Bad request: typeId is invalid"),
                    &locale,
                    None,
                );
            }
        },
    };
    match state
        .service
        .project_ai_text_actions_view(&user, &id, type_id)
        .await
    {
        Ok(view) => {
            let payload = EmptyCollectionHal {
                type_: "Collection",
                total: 0,
                count: 0,
                embedded: EmptyEmbeddedElements {
                    elements: Vec::new(),
                },
                links: CollectionLinks {
                    self_link: HalLink::new(format!(
                        "{}/projects/{}/ai_text_actions?typeId={}",
                        state.config.api_v3_root(),
                        view.project_id,
                        view.type_id
                    )),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn oauth_client_credentials_get(
    State(state): State<AppState>,
    Path(_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    if !user.active_admin() {
        return error_response(
            &state.config,
            &ApiError::missing_permission(),
            &locale,
            None,
        );
    }
    error_response(&state.config, &ApiError::not_found(), &locale, None)
}

async fn custom_field_items_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    if id.parse::<i64>().is_err() {
        return error_response(
            &state.config,
            &ApiError::bad_request("Bad request: id is invalid"),
            &locale,
            None,
        );
    }
    error_response(&state.config, &ApiError::not_found(), &locale, None)
}

async fn custom_field_item_branch_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    if id.parse::<i64>().is_err() {
        return error_response(
            &state.config,
            &ApiError::bad_request("Bad request: id is invalid"),
            &locale,
            None,
        );
    }
    error_response(&state.config, &ApiError::not_found(), &locale, None)
}

fn meeting_hal(view: MeetingView, api_root: &str, embed: bool) -> MeetingHal {
    let record = &view.record;
    let id = record.id;
    let attachments_href = format!("{api_root}/meetings/{id}/attachments");
    let author_id = view.author.id;
    let author_name = view.author.name.clone();
    let participant_links: Vec<HalLink> = view
        .participants
        .iter()
        .map(|participant| HalLink {
            href: format!("{api_root}/users/{}", participant.id),
            title: Some(participant.name.clone()),
            rel_type: None,
            method: None,
        })
        .collect();
    let method_link = |href: String, method: &'static str| HalLink {
        href,
        title: None,
        rel_type: None,
        method: Some(method.to_string()),
    };
    let links = MeetingLinksHal {
        attachments: HalLink::new(attachments_href.clone()),
        add_attachment: view
            .can_add_attachment
            .then(|| method_link(attachments_href.clone(), "post")),
        self_link: HalLink {
            href: format!("{api_root}/meetings/{id}"),
            title: Some(record.title.clone()),
            rel_type: None,
            method: None,
        },
        schema: HalLink::new(format!("{api_root}/meetings/schema")),
        update: view
            .can_edit
            .then(|| method_link(format!("{api_root}/meetings/{id}/form"), "post")),
        update_immediately: view
            .can_edit
            .then(|| method_link(format!("{api_root}/meetings/{id}"), "patch")),
        delete: view
            .can_delete
            .then(|| method_link(format!("{api_root}/meetings/{id}"), "delete")),
        agenda_items: HalLink::new(format!("{api_root}/meetings/{id}/agenda_items")),
        sections: HalLink::new(format!("{api_root}/meetings/{id}/sections")),
        recurring_meeting: record.recurring_meeting_id.map(|recurring_id| {
            HalLink::new(format!("{api_root}/recurring_meetings/{recurring_id}"))
        }),
        author: HalLink {
            href: format!("{api_root}/users/{author_id}"),
            title: Some(author_name),
            rel_type: None,
            method: None,
        },
        participants: participant_links,
        project: HalLink {
            href: format!("{api_root}/projects/{}", record.project_id),
            title: Some(record.project_name.clone()),
            rel_type: None,
            method: None,
        },
    };
    let embedded = if embed {
        Some(MeetingEmbeddedHal {
            attachments: WorkPackageAttachmentCollectionHal {
                type_: "Collection",
                total: view.attachments_total,
                count: 0,
                embedded: AttachmentCollectionElements {
                    elements: Vec::new(),
                },
                links: CollectionLinks {
                    self_link: HalLink::new(attachments_href),
                },
            },
            author: user_hal(view.author, api_root),
            participants: view
                .participants
                .into_iter()
                .map(|participant| user_hal(participant, api_root))
                .collect(),
            project: project_hal_inner(view.project, api_root, false),
        })
    } else {
        None
    };
    MeetingHal {
        embedded,
        type_: "Meeting",
        id,
        title: record.title.clone(),
        location: record.location.clone(),
        lock_version: record.lock_version,
        start_time: record.start_time.clone(),
        end_time: record.end_time.clone(),
        duration: view.duration_iso,
        state: view.state,
        agenda_sorting_mode: record.agenda_sorting_mode.clone(),
        sharing: record.sharing.clone(),
        template: record.template,
        notify: record.notify,
        created_at: record.created_at.clone(),
        updated_at: record.updated_at.clone(),
        links,
    }
}

async fn meetings_list_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user_without_service_desc(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .meetings_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let base = format!("{api_root}/meetings");
            let filters_json = view.filters_json;
            let sort_json = view.sort_json;
            let make = |offset: &str, size: &str| {
                format!(
                    "{base}?{}",
                    collection_query(&filters_json, offset, size, sort_json.as_deref())
                )
            };
            let page_str = view.page.to_string();
            let page_size_str = view.page_size.to_string();
            let next = (view.page.saturating_mul(view.page_size) < view.total).then(|| {
                HalLink::new(make(
                    &(view.page + 1).to_string(),
                    &view.page_size.to_string(),
                ))
            });
            let previous = (view.page > 1).then(|| {
                HalLink::new(make(
                    &(view.page - 1).to_string(),
                    &view.page_size.to_string(),
                ))
            });
            let elements: Vec<MeetingHal> = view
                .elements
                .into_iter()
                .map(|meeting| meeting_hal(meeting, &api_root, false))
                .collect();
            let payload = MeetingCollectionHal {
                type_: "Collection",
                total: view.total,
                count: elements.len(),
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedMeetings { elements },
                links: MeetingCollectionLinksHal {
                    self_link: HalLink::new(make(&page_str, &page_size_str)),
                    jump_to: TemplatedLink {
                        href: make("{offset}", &page_size_str),
                        templated: true,
                    },
                    change_size: TemplatedLink {
                        href: make(&page_str, "{size}"),
                        templated: true,
                    },
                    previous,
                    next,
                    create_meeting_immediately: view.can_create_meetings.then(|| HalLink {
                        href: format!("{api_root}/meetings"),
                        title: None,
                        rel_type: None,
                        method: Some("post".to_string()),
                    }),
                    create_meeting: view.can_create_meetings.then(|| HalLink {
                        href: format!("{api_root}/meetings/form"),
                        title: None,
                        rel_type: None,
                        method: Some("post".to_string()),
                    }),
                },
            };
            json_response_with_service_desc(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL, false)
        }
        Err(error) => error_response_without_service_desc(&state.config, &error, &locale),
    }
}

async fn meeting_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state.service.meeting_detail_view(&user, parsed_id).await {
        Ok(view) => {
            let payload = meeting_hal(view, &state.config.api_v3_root(), true);
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn meeting_sections_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(meeting_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::bad_request("Bad request: id is invalid"),
            &locale,
            None,
        );
    };
    match state
        .service
        .meeting_sections_list_view(&user, meeting_id)
        .await
    {
        Ok(views) => {
            let api_root = state.config.api_v3_root();
            let elements: Vec<MeetingSectionHal> = views
                .into_iter()
                .map(|view| meeting_section_hal(view, &api_root, false))
                .collect();
            let payload = UnpaginatedCollectionHal::new(
                elements,
                format!("{api_root}/meetings/{meeting_id}/sections"),
            );
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn meeting_section_detail_get(
    State(state): State<AppState>,
    Path((id, section_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(meeting_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::bad_request("Bad request: id is invalid"),
            &locale,
            None,
        );
    };
    let Ok(section_id) = section_id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state
        .service
        .meeting_section_detail_view(&user, Some(meeting_id), section_id)
        .await
    {
        Ok(view) => {
            let payload = meeting_section_hal(view, &state.config.api_v3_root(), true);
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn meeting_section_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(section_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state
        .service
        .meeting_section_detail_view(&user, None, section_id)
        .await
    {
        Ok(view) => {
            let payload = meeting_section_hal(view, &state.config.api_v3_root(), true);
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn meeting_agenda_items_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(meeting_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::bad_request("Bad request: id is invalid"),
            &locale,
            None,
        );
    };
    match state
        .service
        .meeting_agenda_items_list_view(&user, meeting_id)
        .await
    {
        Ok(views) => {
            let api_root = state.config.api_v3_root();
            let elements: Vec<MeetingAgendaItemHal> = views
                .into_iter()
                .map(|view| {
                    meeting_agenda_item_hal(view, &api_root, AgendaItemEmbed::SECTION_OUTCOMES)
                })
                .collect();
            let payload = UnpaginatedCollectionHal::new(
                elements,
                format!("{api_root}/meetings/{meeting_id}/agenda_items"),
            );
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn meeting_agenda_item_detail_get(
    State(state): State<AppState>,
    Path((id, agenda_item_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(meeting_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::bad_request("Bad request: id is invalid"),
            &locale,
            None,
        );
    };
    let Ok(item_id) = agenda_item_id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state
        .service
        .meeting_agenda_item_detail_view(&user, Some(meeting_id), item_id)
        .await
    {
        Ok(view) => {
            let payload =
                meeting_agenda_item_hal(view, &state.config.api_v3_root(), AgendaItemEmbed::SINGLE);
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn meeting_agenda_item_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(item_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state
        .service
        .meeting_agenda_item_detail_view(&user, None, item_id)
        .await
    {
        Ok(view) => {
            let payload =
                meeting_agenda_item_hal(view, &state.config.api_v3_root(), AgendaItemEmbed::SINGLE);
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn meeting_agenda_item_outcomes_get(
    State(state): State<AppState>,
    Path((id, agenda_item_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(meeting_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::bad_request("Bad request: id is invalid"),
            &locale,
            None,
        );
    };
    let Ok(item_id) = agenda_item_id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::bad_request("Bad request: agenda_item_id is invalid"),
            &locale,
            None,
        );
    };
    match state
        .service
        .meeting_outcomes_list_view(&user, meeting_id, item_id)
        .await
    {
        Ok(views) => {
            let api_root = state.config.api_v3_root();
            let elements: Vec<MeetingOutcomeHal> = views
                .into_iter()
                .map(|view| meeting_outcome_hal(view, &api_root, false))
                .collect();
            let payload = UnpaginatedCollectionHal::new(
                elements,
                format!("{api_root}/meetings/{meeting_id}/agenda_items/{item_id}/outcomes"),
            );
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn meeting_agenda_item_outcome_detail_get(
    State(state): State<AppState>,
    Path((id, agenda_item_id, outcome_id)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(meeting_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::bad_request("Bad request: id is invalid"),
            &locale,
            None,
        );
    };
    let Ok(item_id) = agenda_item_id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::bad_request("Bad request: agenda_item_id is invalid"),
            &locale,
            None,
        );
    };
    let Ok(outcome_id) = outcome_id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state
        .service
        .meeting_outcome_detail_view(&user, Some(meeting_id), Some(item_id), outcome_id)
        .await
    {
        Ok(view) => {
            let payload = meeting_outcome_hal(view, &state.config.api_v3_root(), true);
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn meeting_outcome_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(outcome_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state
        .service
        .meeting_outcome_detail_view(&user, None, None, outcome_id)
        .await
    {
        Ok(view) => {
            let payload = meeting_outcome_hal(view, &state.config.api_v3_root(), true);
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn meeting_attachments_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(meeting_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::bad_request("Bad request: id is invalid"),
            &locale,
            None,
        );
    };
    match state
        .service
        .meeting_attachments_view(&user, meeting_id)
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let payload = EmptyCollectionHal {
                type_: "Collection",
                total: view.total as usize,
                count: 0,
                embedded: EmptyEmbeddedElements {
                    elements: Vec::new(),
                },
                links: CollectionLinks {
                    self_link: HalLink::new(format!(
                        "{api_root}/meetings/{}/attachments",
                        view.meeting_id
                    )),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn work_package_meeting_agenda_items_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(work_package_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::not_found_with(
                "The work package you are looking for cannot be found or has been deleted.",
            ),
            &locale,
            None,
        );
    };
    match state
        .service
        .work_package_meeting_agenda_items_view(&user, work_package_id)
        .await
    {
        Ok(views) => {
            let api_root = state.config.api_v3_root();
            let elements: Vec<MeetingAgendaItemHal> = views
                .into_iter()
                .map(|view| {
                    meeting_agenda_item_hal(
                        view,
                        &api_root,
                        AgendaItemEmbed::MEETING_SECTION_OUTCOMES,
                    )
                })
                .collect();
            let payload = UnpaginatedCollectionHal::new(
                elements,
                format!("{api_root}/work_packages/{work_package_id}/meeting_agenda_items"),
            );
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn meetings_schema_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let user = match require_authenticated_user_without_service_desc(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.meeting_schema_view(&user).await {
        Ok(()) => {
            let api_root = state.config.api_v3_root();
            let body = schema_bodies::MEETINGS_SCHEMA_BODY.replace("@API_ROOT@", &api_root);
            raw_json_response(body, SUCCESS_CACHE_CONTROL, false)
        }
        Err(error) => error_response_without_service_desc(&state.config, &error, &locale),
    }
}

async fn memberships_schema_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.membership_schema_view(&user).await {
        Ok(()) => {
            let api_root = state.config.api_v3_root();
            let body = schema_bodies::MEMBERSHIPS_SCHEMA_BODY.replace("@API_ROOT@", &api_root);
            raw_json_response(body, SUCCESS_CACHE_CONTROL, true)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn projects_schema_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.project_schema_view(&user).await {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let body = schema_bodies::PROJECTS_SCHEMA_BODY
                .replace("@API_ROOT@", &api_root)
                .replace(
                    "@PARENT_REQUIRED@",
                    if view.parent_required {
                        "true"
                    } else {
                        "false"
                    },
                );
            raw_json_response(body, SUCCESS_CACHE_CONTROL, true)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn users_schema_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.user_schema_view(&user).await {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let template = if view.is_admin {
                schema_bodies::USERS_SCHEMA_ADMIN_BODY
            } else {
                schema_bodies::USERS_SCHEMA_NON_ADMIN_BODY
            };
            let body = template.replace("@API_ROOT@", &api_root);
            raw_json_response(body, SUCCESS_CACHE_CONTROL, true)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn work_package_sums_schema_get(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.work_package_sums_schema_view(&user).await {
        Ok(()) => {
            let api_root = state.config.api_v3_root();
            let body =
                schema_bodies::WORK_PACKAGE_SUMS_SCHEMA_BODY.replace("@API_ROOT@", &api_root);
            raw_json_response(body, SUCCESS_CACHE_CONTROL, true)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn recurring_meetings_list_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user_without_service_desc(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .recurring_meetings_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let elements: Vec<RecurringMeetingHal> = view
                .elements
                .into_iter()
                .map(|element| recurring_meeting_hal(element, &api_root, false))
                .collect();
            let count = elements.len();
            let links = collection_links(
                &format!("{api_root}/recurring_meetings"),
                &view.filters_json,
                view.page,
                view.page_size,
                view.total,
                view.sort_json.as_deref(),
                None,
            );
            let payload = RecurringMeetingCollectionHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedRecurringMeetings { elements },
                links,
            };
            json_response_with_service_desc(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL, false)
        }
        Err(error) => error_response_without_service_desc(&state.config, &error, &locale),
    }
}

async fn recurring_meeting_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user_without_service_desc(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(meeting_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state
        .service
        .recurring_meeting_detail_view(&user, meeting_id)
        .await
    {
        Ok(view) => {
            let payload = recurring_meeting_hal(view, &state.config.api_v3_root(), true);
            json_response_with_service_desc(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL, false)
        }
        Err(error) => error_response_without_service_desc(&state.config, &error, &locale),
    }
}

fn parse_occurrence_route_id(raw: &str) -> Option<i64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let bytes = trimmed.as_bytes();
    let mut index = 0usize;
    let mut negative = false;
    if bytes[index] == b'+' {
        index += 1;
    } else if bytes[index] == b'-' {
        negative = true;
        index += 1;
    }
    if index + 2 <= bytes.len()
        && bytes[index] == b'0'
        && (bytes[index + 1] == b'd' || bytes[index + 1] == b'D')
    {
        index += 2;
    }
    let mut digits = String::new();
    let mut saw_digit = false;
    let mut prev_underscore = true;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_digit() {
            digits.push(char::from(byte));
            saw_digit = true;
            prev_underscore = false;
        } else if byte == b'_' {
            if prev_underscore {
                return None;
            }
            prev_underscore = true;
        } else {
            return None;
        }
        index += 1;
    }
    if !saw_digit || prev_underscore {
        return None;
    }
    let mut parsed: i64 = 0;
    for ch in digits.chars() {
        let digit = ch.to_digit(10)?;
        parsed = parsed.checked_mul(10)?.checked_add(i64::from(digit))?;
    }
    if negative {
        parsed.checked_neg()
    } else {
        Some(parsed)
    }
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn percent_decode_query_component(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                match (hex_digit(bytes[index + 1]), hex_digit(bytes[index + 2])) {
                    (Some(high), Some(low)) => {
                        out.push(high * 16 + low);
                        index += 3;
                    }
                    _ => {
                        out.push(b'%');
                        index += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

enum UpcomingLimitError {
    Invalid,
    BadQuery,
}

fn parse_upcoming_limit(raw_query: Option<&str>) -> Result<i64, UpcomingLimitError> {
    const DEFAULT_LIMIT: i64 = 20;
    let Some(raw_query) = raw_query else {
        return Ok(DEFAULT_LIMIT);
    };
    let mut last_limit: Option<String> = None;
    let mut invalid = false;
    let mut saw_scalar = false;
    for pair in raw_query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key_raw, value_raw) = match pair.split_once('=') {
            Some((key, value)) => (key, value),
            None => (pair, ""),
        };
        let key = percent_decode_query_component(key_raw);
        let value = percent_decode_query_component(value_raw);
        if key == "limit" {
            saw_scalar = true;
            invalid = false;
            last_limit = Some(value);
        } else if key.starts_with("limit[") {
            if saw_scalar {
                return Err(UpcomingLimitError::BadQuery);
            }
            invalid = true;
            last_limit = None;
        }
    }
    if invalid {
        return Err(UpcomingLimitError::Invalid);
    }
    match last_limit {
        None => Ok(DEFAULT_LIMIT),
        Some(text) if text.trim().is_empty() => Ok(DEFAULT_LIMIT),
        Some(text) => parse_occurrence_route_id(&text).ok_or(UpcomingLimitError::Invalid),
    }
}

fn meeting_occurrences_response(
    config: &WebConfig,
    views: Vec<MeetingOccurrenceView>,
    recurring_meeting_id: i64,
    action: &str,
) -> Response {
    let api_root = config.api_v3_root();
    let elements: Vec<MeetingOccurrenceHal> = views
        .into_iter()
        .map(|view| meeting_occurrence_hal(view, &api_root))
        .collect();
    let self_href =
        format!("{api_root}/recurring_meetings/{recurring_meeting_id}/occurrences/{action}");
    let payload = UnpaginatedCollectionHal::new(elements, self_href);
    json_response_with_service_desc(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL, false)
}

async fn recurring_meeting_occurrences_get(
    state: AppState,
    headers: HeaderMap,
    id: String,
    cancelled: bool,
) -> Response {
    if id.contains('.') {
        return fallback(State(state), headers).await;
    }
    let Some(meeting_id) = parse_occurrence_route_id(&id) else {
        let locale = resolve_locale(None, &headers, &state.config);
        return error_response_without_service_desc(
            &state.config,
            &ApiError::bad_request("Bad request: id is invalid"),
            &locale,
        );
    };
    let user = match require_authenticated_user_without_service_desc(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .recurring_meeting_occurrences_view(&user, meeting_id, cancelled)
        .await
    {
        Ok(views) => meeting_occurrences_response(
            &state.config,
            views,
            meeting_id,
            if cancelled { "cancelled" } else { "open" },
        ),
        Err(error) => error_response_without_service_desc(&state.config, &error, &locale),
    }
}

async fn recurring_meeting_occurrences_upcoming_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    if id.contains('.') {
        return fallback(State(state), headers).await;
    }
    let parsed_id = parse_occurrence_route_id(&id);
    let parsed_limit = parse_upcoming_limit(raw_query.as_deref());
    if matches!(parsed_limit, Err(UpcomingLimitError::BadQuery)) {
        return collection_query_bad_request_response();
    }
    let parsed_limit = parsed_limit.map_err(|_| ());
    if parsed_id.is_none() || parsed_limit.is_err() {
        let mut parts: Vec<&str> = Vec::new();
        if parsed_limit.is_err() {
            parts.push("limit is invalid");
        }
        if parsed_id.is_none() {
            parts.push("id is invalid");
        }
        let locale = resolve_locale(None, &headers, &state.config);
        return error_response_without_service_desc(
            &state.config,
            &ApiError::bad_request(format!("Bad request: {}", parts.join(", "))),
            &locale,
        );
    }
    let meeting_id = parsed_id.unwrap_or_default();
    let limit = parsed_limit.unwrap_or(20);
    let user = match require_authenticated_user_without_service_desc(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .recurring_meeting_upcoming_occurrences_view(&user, meeting_id, limit)
        .await
    {
        Ok(views) => meeting_occurrences_response(&state.config, views, meeting_id, "upcoming"),
        Err(error) => error_response_without_service_desc(&state.config, &error, &locale),
    }
}

async fn recurring_meeting_occurrences_past_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if id.contains('.') {
        return fallback(State(state), headers).await;
    }
    let Some(meeting_id) = parse_occurrence_route_id(&id) else {
        let locale = resolve_locale(None, &headers, &state.config);
        return error_response_without_service_desc(
            &state.config,
            &ApiError::bad_request("Bad request: id is invalid"),
            &locale,
        );
    };
    let user = match require_authenticated_user_without_service_desc(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .recurring_meeting_past_occurrences_view(&user, meeting_id)
        .await
    {
        Ok(views) => meeting_occurrences_response(&state.config, views, meeting_id, "past"),
        Err(error) => error_response_without_service_desc(&state.config, &error, &locale),
    }
}

async fn recurring_meeting_occurrences_open_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    recurring_meeting_occurrences_get(state, headers, id, false).await
}

async fn recurring_meeting_occurrences_cancelled_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    recurring_meeting_occurrences_get(state, headers, id, true).await
}

async fn version_workspaces_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let Ok(version_id) = id.parse::<i64>() else {
        let locale = resolve_locale(None, &headers, &state.config);
        return error_response(
            &state.config,
            &ApiError::bad_request("Bad request: id is invalid"),
            &locale,
            None,
        );
    };
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .version_workspaces_view(&user, version_id, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let filters_json = view.filters_json;
            let sort_json = view.sort_json;
            let elements: Vec<ProjectHal> = view
                .elements
                .into_iter()
                .map(|element| project_hal_inner(element, &api_root, false))
                .collect();
            let count = elements.len();
            let representations_base = format!("{}/projects", state.config.url_root);
            let links = collection_links(
                &format!("{api_root}/versions/{version_id}/workspaces"),
                &filters_json,
                view.page,
                view.page_size,
                view.total,
                sort_json.as_deref(),
                Some(&representations_base),
            );
            let payload = ProjectCollectionPageHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedProjects { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn documents_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user_without_service_desc(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .documents_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let links = collection_links_without_filters(
                &format!("{api_root}/documents"),
                view.page,
                view.page_size,
                view.total,
            );
            let payload = PageCollectionHal::<serde_json::Value>::empty(
                view.total,
                view.page,
                view.page_size,
                links,
            );
            json_response_with_service_desc(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL, false)
        }
        Err(error) => error_response_without_service_desc(&state.config, &error, &locale),
    }
}

async fn document_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user_without_service_desc(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    if id.parse::<i64>().is_err() {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    }
    error_response_without_service_desc(&state.config, &ApiError::not_found(), &locale)
}

async fn project_budgets_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.project_budgets_view(&user, &id).await {
        Ok(project_id) => {
            let api_root = state.config.api_v3_root();
            let payload = EmptyCollectionHal {
                type_: "Collection",
                total: 0,
                count: 0,
                embedded: EmptyEmbeddedElements {
                    elements: Vec::new(),
                },
                links: CollectionLinks {
                    self_link: HalLink::new(format!("{api_root}/projects/{project_id}/budgets")),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn budget_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user_without_service_desc(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    if id.parse::<i64>().is_err() {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    }
    error_response_without_service_desc(&state.config, &ApiError::not_found(), &locale)
}

async fn principal_hourly_rates_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Ok(principal_id) = id.parse::<i64>() else {
        let locale = resolve_locale(None, &headers, &state.config);
        return error_response(
            &state.config,
            &ApiError::bad_request("Bad request: id is invalid"),
            &locale,
            None,
        );
    };
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .principal_hourly_rates_view(&user, principal_id)
        .await
    {
        Ok(principal_id) => {
            let api_root = state.config.api_v3_root();
            let payload = EmptyCollectionHal {
                type_: "Collection",
                total: 0,
                count: 0,
                embedded: EmptyEmbeddedElements {
                    elements: Vec::new(),
                },
                links: CollectionLinks {
                    self_link: HalLink::new(format!(
                        "{api_root}/principals/{principal_id}/hourly_rates"
                    )),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn principal_hourly_rate_detail_get(
    State(state): State<AppState>,
    Path((id, rate_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let Ok(principal_id) = id.parse::<i64>() else {
        let locale = resolve_locale(None, &headers, &state.config);
        return error_response(
            &state.config,
            &ApiError::bad_request("Bad request: id is invalid"),
            &locale,
            None,
        );
    };
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(rate_id) = rate_id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state
        .service
        .principal_hourly_rate_detail_view(&user, principal_id, rate_id)
        .await
    {
        Ok(()) => error_response(&state.config, &ApiError::not_found(), &locale, None),
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn sprints_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user_without_service_desc(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .sprints_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let links = collection_links(
                &format!("{api_root}/sprints"),
                "[]",
                view.page,
                view.page_size,
                view.total,
                None,
                None,
            );
            let payload = PageCollectionHal::<serde_json::Value>::empty(
                view.total,
                view.page,
                view.page_size,
                links,
            );
            json_response_with_service_desc(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL, false)
        }
        Err(error) => error_response_without_service_desc(&state.config, &error, &locale),
    }
}

async fn sprint_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user_without_service_desc(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    if id.parse::<i64>().is_err() {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    }
    error_response_without_service_desc(&state.config, &ApiError::not_found(), &locale)
}

async fn project_sprints_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .project_sprints_view(&user, &id, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let links = collection_links(
                &format!("{api_root}/sprints"),
                "[]",
                view.page,
                view.page_size,
                view.total,
                None,
                None,
            );
            let payload = PageCollectionHal::<serde_json::Value>::empty(
                view.total,
                view.page,
                view.page_size,
                links,
            );
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn work_package_file_links_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(work_package_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::not_found_with(
                "The work package you are looking for cannot be found or has been deleted.",
            ),
            &locale,
            None,
        );
    };
    match state
        .service
        .work_package_file_links_view(&user, work_package_id, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let links = collection_links_without_filters(
                &format!("{api_root}/work_packages/{work_package_id}/file_links"),
                view.page,
                view.page_size,
                view.total,
            );
            let payload = PageCollectionHal::<serde_json::Value>::empty(
                view.total,
                view.page,
                view.page_size,
                links,
            );
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn file_link_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user_without_service_desc(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    if id.parse::<i64>().is_err() {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    }
    error_response_without_service_desc(&state.config, &ApiError::not_found(), &locale)
}

async fn portfolios_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .portfolios_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let select_base = format!("{}/projects", state.config.api_v3_root());
            if let Some(response) = project_collection_select_response(
                &view,
                raw_query.as_deref(),
                &select_base,
                "Portfolio",
                &state.config,
                &locale,
            ) {
                return response;
            }
            let api_root = state.config.api_v3_root();
            let filters_json = view.filters_json;
            let sort_json = view.sort_json;
            let elements: Vec<ProjectHal> = view
                .elements
                .into_iter()
                .map(|element| project_hal_inner(element, &api_root, false))
                .collect();
            let count = elements.len();
            let representations_base = format!("{}/projects", state.config.url_root);
            let links = collection_links(
                &format!("{api_root}/projects"),
                &filters_json,
                view.page,
                view.page_size,
                view.total,
                sort_json.as_deref(),
                Some(&representations_base),
            );
            let payload = ProjectCollectionPageHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedProjects { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn programs_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .programs_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let select_base = format!("{}/projects", state.config.api_v3_root());
            if let Some(response) = project_collection_select_response(
                &view,
                raw_query.as_deref(),
                &select_base,
                "Program",
                &state.config,
                &locale,
            ) {
                return response;
            }
            let api_root = state.config.api_v3_root();
            let filters_json = view.filters_json;
            let sort_json = view.sort_json;
            let elements: Vec<ProjectHal> = view
                .elements
                .into_iter()
                .map(|element| project_hal_inner(element, &api_root, false))
                .collect();
            let count = elements.len();
            let representations_base = format!("{}/projects", state.config.url_root);
            let links = collection_links(
                &format!("{api_root}/projects"),
                &filters_json,
                view.page,
                view.page_size,
                view.total,
                sort_json.as_deref(),
                Some(&representations_base),
            );
            let payload = ProjectCollectionPageHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedProjects { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn portfolio_or_program_detail_get(
    State(state): State<AppState>,
    Path(_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    error_response(&state.config, &ApiError::not_found(), &locale, None)
}

async fn custom_action_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.custom_action_detail_view(&user, &id).await {
        Ok(()) => error_response(&state.config, &ApiError::not_found(), &locale, None),
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn notification_details_record_get(
    State(state): State<AppState>,
    Path((_notification_id, _id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    error_response(&state.config, &ApiError::not_found(), &locale, None)
}

async fn attachment_uploaded_get(
    State(state): State<AppState>,
    Path(_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    error_response(&state.config, &ApiError::not_found(), &locale, None)
}

fn render_grid_bodies_template(
    template: &str,
    api_root: &str,
    base_url: &str,
    web_root: &str,
) -> String {
    template
        .replace("@API_ROOT@", api_root)
        .replace("@BASE_URL@", base_url)
        .replace("@WEB_ROOT@", web_root)
}

fn ruby_to_i(raw: &str) -> i64 {
    let mut chars = raw.trim_start().chars().peekable();
    let mut sign = 1i64;
    if let Some(&ch) = chars.peek() {
        if ch == '-' {
            sign = -1;
            chars.next();
        } else if ch == '+' {
            chars.next();
        }
    }
    let mut value: i64 = 0;
    let mut any = false;
    for ch in chars {
        let Some(digit) = ch.to_digit(10) else {
            break;
        };
        any = true;
        value = value.saturating_mul(10).saturating_add(i64::from(digit));
    }
    if any {
        sign.saturating_mul(value)
    } else {
        0
    }
}

async fn grids_list_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let offset = query
        .offset
        .as_deref()
        .map(ruby_to_i)
        .filter(|value| *value > 0)
        .unwrap_or(1);
    let page_size = match query.page_size.as_deref() {
        None => 30,
        Some(raw) => {
            let value = ruby_to_i(raw);
            if value < 0 {
                1000
            } else {
                value
            }
        }
    };
    let visible_ids = match state.service.visible_grid_ids_view(&user).await {
        Ok(ids) => ids,
        Err(error) => return error_response(&state.config, &error, &locale, None),
    };
    let ids: Vec<i64> = visible_ids
        .into_iter()
        .filter(|id| grid_bodies::grid_template(*id).is_some())
        .collect();
    let total = ids.len() as i64;
    let start = offset.saturating_sub(1).saturating_mul(page_size);
    let start_index = usize::try_from(start).unwrap_or(usize::MAX);
    let page_ids: Vec<i64> = if page_size > 0 && start_index < ids.len() {
        let size = usize::try_from(page_size).unwrap_or(usize::MAX);
        let end = start_index.saturating_add(size).min(ids.len());
        ids[start_index..end].to_vec()
    } else {
        Vec::new()
    };
    let api_root = state.config.api_v3_root();
    let base_url = state.config.base_url();
    let web_root = state.config.url_root.as_str();
    let elements: Vec<String> = page_ids
        .iter()
        .filter_map(|id| grid_bodies::grid_template(*id))
        .map(|template| render_grid_bodies_template(template, &api_root, &base_url, web_root))
        .collect();
    let count = elements.len();
    let links =
        collection_links_without_filters(&format!("{api_root}/grids"), offset, page_size, total);
    let links_json = serde_json::to_string(&links).unwrap_or_else(|_| "{}".to_string());
    let body = format!(
        "{{\"_type\":\"Collection\",\"total\":{total},\"count\":{count},\"pageSize\":{page_size},\"offset\":{offset},\"_embedded\":{{\"elements\":[{}]}},\"_links\":{links_json}}}",
        elements.join(",")
    );
    raw_json_response(body, SUCCESS_CACHE_CONTROL, true)
}

async fn grids_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(grid_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    if grid_id <= 0 {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    }
    match state.service.grid_visible_view(&user, grid_id).await {
        Ok(true) => {}
        Ok(false) => return error_response(&state.config, &ApiError::not_found(), &locale, None),
        Err(error) => return error_response(&state.config, &error, &locale, None),
    }
    let Some(template) = grid_bodies::grid_template(grid_id) else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    let body = render_grid_bodies_template(
        template,
        &state.config.api_v3_root(),
        &state.config.base_url(),
        state.config.url_root.as_str(),
    );
    raw_json_response(body, SUCCESS_CACHE_CONTROL, true)
}

async fn grids_attachments_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Ok(grid_id) = id.parse::<i64>() else {
        let locale = resolve_locale(None, &headers, &state.config);
        return error_response(
            &state.config,
            &ApiError::bad_request("Bad request: id is invalid"),
            &locale,
            None,
        );
    };
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let attachment_ids = match state.service.grid_attachments_view(&user, grid_id).await {
        Ok(Some(ids)) => ids,
        Ok(None) => return error_response(&state.config, &ApiError::not_found(), &locale, None),
        Err(error) => return error_response(&state.config, &error, &locale, None),
    };
    let api_root = state.config.api_v3_root();
    let base_url = state.config.base_url();
    let web_root = state.config.url_root.as_str();
    let elements: Vec<String> = attachment_ids
        .iter()
        .filter_map(|attachment_id| grid_bodies::attachment_element_template(*attachment_id))
        .map(|template| render_grid_bodies_template(template, &api_root, &base_url, web_root))
        .collect();
    let total = elements.len();
    let body = format!(
        "{{\"_type\":\"Collection\",\"total\":{total},\"count\":{total},\"_embedded\":{{\"elements\":[{}]}},\"_links\":{{\"self\":{{\"href\":\"{api_root}/grids/{grid_id}/attachments\"}}}}}}",
        elements.join(",")
    );
    raw_json_response(body, SUCCESS_CACHE_CONTROL, true)
}

async fn attachment_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(attachment_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    if attachment_id <= 0 {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    }
    match state
        .service
        .attachment_visible_view(&user, attachment_id)
        .await
    {
        Ok(true) => {}
        Ok(false) => return error_response(&state.config, &ApiError::not_found(), &locale, None),
        Err(error) => return error_response(&state.config, &error, &locale, None),
    }
    let Some(template) = grid_bodies::attachment_template(attachment_id) else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    let body = render_grid_bodies_template(
        template,
        &state.config.api_v3_root(),
        &state.config.base_url(),
        state.config.url_root.as_str(),
    );
    raw_json_response(body, SUCCESS_CACHE_CONTROL, true)
}

async fn user_schema_record_get(
    State(state): State<AppState>,
    Path(_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    error_response(&state.config, &ApiError::not_found(), &locale, None)
}

async fn post_attachments_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if id.parse::<i64>().is_err() {
        let locale = resolve_locale(None, &headers, &state.config);
        return error_response(
            &state.config,
            &ApiError::bad_request("Bad request: id is invalid"),
            &locale,
            None,
        );
    }
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    error_response(&state.config, &ApiError::not_found(), &locale, None)
}

async fn project_storages_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user_without_service_desc(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let params = query.into_params();
    let offset = params
        .offset
        .as_deref()
        .and_then(|value| value.parse::<i64>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(1);
    let page_size = params
        .page_size
        .as_deref()
        .and_then(|value| value.parse::<i64>().ok())
        .filter(|value| *value >= 0)
        .unwrap_or(20);
    let api_root = state.config.api_v3_root();
    let payload = EmptyCollectionHal {
        type_: "Collection",
        total: 0,
        count: 0,
        embedded: EmptyEmbeddedElements {
            elements: Vec::new(),
        },
        links: CollectionLinks {
            self_link: HalLink::new(format!(
                "{api_root}/project_storages?filters=%5B%5D&offset={offset}&pageSize={page_size}"
            )),
        },
    };
    let _ = locale;
    json_response_with_service_desc(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL, false)
}

async fn project_storage_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user_without_service_desc(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    if id.parse::<i64>().is_err() {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    }
    error_response_without_service_desc(&state.config, &ApiError::not_found(), &locale)
}

async fn storages_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let user = match require_authenticated_user_without_service_desc(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let _locale = resolve_locale(Some(&user), &headers, &state.config);
    let api_root = state.config.api_v3_root();
    let payload = EmptyCollectionHal {
        type_: "Collection",
        total: 0,
        count: 0,
        embedded: EmptyEmbeddedElements {
            elements: Vec::new(),
        },
        links: CollectionLinks {
            self_link: HalLink::new(format!("{api_root}/storages?filters=%5B%5D")),
        },
    };
    json_response_with_service_desc(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL, false)
}

async fn storage_detail_get(
    State(state): State<AppState>,
    Path(storage_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user_without_service_desc(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    if storage_id.parse::<i64>().is_err() {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    }
    error_response_without_service_desc(&state.config, &ApiError::not_found(), &locale)
}

async fn storage_nested_not_found_get(
    State(state): State<AppState>,
    Path(storage_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user_without_service_desc(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    if storage_id.parse::<i64>().is_err() {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    }
    error_response_without_service_desc(&state.config, &ApiError::not_found(), &locale)
}

async fn storage_file_detail_get(
    State(state): State<AppState>,
    Path((storage_id, _file_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user_without_service_desc(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    if storage_id.parse::<i64>().is_err() {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    }
    error_response_without_service_desc(&state.config, &ApiError::not_found(), &locale)
}

async fn file_link_subresource_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user_without_service_desc(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    if id.parse::<i64>().is_err() {
        return error_response_without_service_desc(
            &state.config,
            &ApiError::bad_request("Bad request: file_link_id is invalid"),
            &locale,
        );
    }
    error_response_without_service_desc(&state.config, &ApiError::not_found(), &locale)
}

fn render_plain_response(status: StatusCode, body: &'static str) -> Response {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain")
        .header(header::CACHE_CONTROL, ERROR_CACHE_CONTROL)
        .header(header::LINK, SERVICE_DESC_LINK)
        .header(header::VARY, VARY_VALUE)
        .header("x-content-type-options", "nosniff")
        .header("x-frame-options", "SAMEORIGIN")
        .header("content-security-policy", BASELINE_CSP)
        .body(Body::from(body))
        .unwrap_or_else(|_| Response::new(Body::empty()))
}

fn render_type_not_supported_response(content_type: &str) -> Response {
    let message = format!(
        "Expected CONTENT-TYPE to be 'application/json application/hal+json text/plain' but got '{content_type}'."
    );
    let payload = ErrorHal {
        type_: "Error",
        error_identifier: "urn:openproject-org:api:v3:errors:TypeNotSupported",
        message: &message,
        embedded: None,
    };
    json_response(
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
        &payload,
        ERROR_CACHE_CONTROL,
    )
}

async fn render_post_any(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let _ = user;
    let body_bytes = axum::body::to_bytes(body, 1024 * 1024)
        .await
        .unwrap_or_default();
    let Some(content_type) = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
    else {
        if body_bytes.is_empty() {
            return render_plain_response(
                StatusCode::NOT_ACCEPTABLE,
                "Missing content-type header",
            );
        }
        return render_type_not_supported_response("application/x-www-form-urlencoded");
    };
    let media_type = content_type.split(';').next().unwrap_or("").trim();
    if !matches!(
        media_type,
        "application/json" | "application/hal+json" | "text/plain"
    ) {
        return render_type_not_supported_response(media_type);
    }
    with_common_headers(
        Response::builder().status(StatusCode::GONE),
        ERROR_CACHE_CONTROL,
        true,
    )
    .body(Body::from("410"))
    .unwrap_or_else(|_| Response::new(Body::empty()))
}

#[derive(Debug, Serialize)]
struct CapabilityLinkHref {
    href: String,
}

#[derive(Debug, Serialize)]
struct CapabilityLinkTitle {
    href: String,
    title: String,
}

#[derive(Debug, Serialize)]
struct CapabilityTemplatedLink {
    href: String,
    templated: bool,
}

#[derive(Debug, Serialize)]
struct CapabilityElementLinks {
    #[serde(rename = "self")]
    self_link: CapabilityLinkHref,
    action: CapabilityLinkHref,
    context: CapabilityLinkTitle,
    principal: CapabilityLinkTitle,
}

#[derive(Debug, Serialize)]
struct CapabilityElementHal {
    id: String,
    #[serde(rename = "_type")]
    type_: &'static str,
    #[serde(rename = "_links")]
    links: CapabilityElementLinks,
}

#[derive(Debug, Serialize)]
struct CapabilityEmbeddedHal {
    elements: Vec<CapabilityElementHal>,
}

#[derive(Debug, Serialize)]
struct CapabilityCollectionLinks {
    #[serde(rename = "self")]
    self_link: CapabilityLinkHref,
    #[serde(rename = "jumpTo")]
    jump_to: CapabilityTemplatedLink,
    #[serde(rename = "changeSize")]
    change_size: CapabilityTemplatedLink,
    #[serde(rename = "nextByOffset", skip_serializing_if = "Option::is_none")]
    next: Option<CapabilityLinkHref>,
    #[serde(rename = "previousByOffset", skip_serializing_if = "Option::is_none")]
    previous: Option<CapabilityLinkHref>,
}

#[derive(Debug, Serialize)]
struct CapabilityCollectionHal {
    #[serde(rename = "_type")]
    type_: &'static str,
    count: usize,
    total: i64,
    #[serde(rename = "_links")]
    links: CapabilityCollectionLinks,
    offset: i64,
    #[serde(rename = "pageSize")]
    page_size: i64,
    #[serde(rename = "_embedded", skip_serializing_if = "Option::is_none")]
    embedded: Option<CapabilityEmbeddedHal>,
}

#[derive(Debug, Serialize)]
struct CapabilityTotalHal {
    total: i64,
}

#[derive(Debug, Serialize)]
struct CapabilityIdHal {
    id: String,
}

#[derive(Debug, Serialize)]
struct CapabilityElementsIdHal {
    elements: Vec<CapabilityIdHal>,
}

#[derive(Debug, Serialize)]
struct CapabilityOnlyEmbeddedHal {
    #[serde(rename = "_embedded")]
    embedded: CapabilityElementsIdHal,
}

fn capability_element_hal(view: CapabilityView, api_root: &str) -> CapabilityElementHal {
    let context_href = match view.context_id {
        None => format!("{api_root}/capabilities/contexts/global"),
        Some(id) => match view.workspace_type.as_deref() {
            Some("program") => format!("{api_root}/programs/{id}"),
            Some("portfolio") => format!("{api_root}/portfolios/{id}"),
            _ => format!("{api_root}/projects/{id}"),
        },
    };
    let principal_href = match view.principal_type.as_str() {
        "Group" => format!("{api_root}/groups/{}", view.principal_id),
        "PlaceholderUser" => format!("{api_root}/placeholder_users/{}", view.principal_id),
        _ => format!("{api_root}/users/{}", view.principal_id),
    };
    CapabilityElementHal {
        id: view.id.clone(),
        type_: "Capability",
        links: CapabilityElementLinks {
            self_link: CapabilityLinkHref {
                href: format!("{api_root}/capabilities/{}", view.id),
            },
            action: CapabilityLinkHref {
                href: format!("{api_root}/actions/{}", view.action),
            },
            context: CapabilityLinkTitle {
                href: context_href,
                title: view.context_title,
            },
            principal: CapabilityLinkTitle {
                href: principal_href,
                title: view.principal_title,
            },
        },
    }
}

fn capability_collection_query(
    filters_json: &str,
    offset: &str,
    page_size: &str,
    select_param: &str,
    sort_json: Option<&str>,
) -> String {
    let mut query = format!(
        "filters={}&offset={}&pageSize={}&select={}",
        encode_query_component(filters_json),
        encode_query_component(offset),
        encode_query_component(page_size),
        encode_query_component(select_param)
    );
    if let Some(sort_json) = sort_json {
        query.push_str("&sortBy=");
        query.push_str(&encode_query_component(sort_json));
    }
    query
}

fn capability_collection_links(
    base_path: &str,
    filters_json: &str,
    page: i64,
    page_size: i64,
    total: i64,
    sort_json: Option<&str>,
    select_param: &str,
) -> CapabilityCollectionLinks {
    let page_size_str = page_size.to_string();
    let page_str = page.to_string();
    let make = |offset_str: &str, size_str: &str| -> String {
        format!(
            "{base_path}?{}",
            capability_collection_query(
                filters_json,
                offset_str,
                size_str,
                select_param,
                sort_json
            )
        )
    };
    let self_link = CapabilityLinkHref {
        href: make(&page_str, &page_size_str),
    };
    let jump_to = CapabilityTemplatedLink {
        href: make("{offset}", &page_size_str),
        templated: true,
    };
    let change_size = CapabilityTemplatedLink {
        href: make(&page_str, "{size}"),
        templated: true,
    };
    let next = (page.saturating_mul(page_size) < total).then(|| CapabilityLinkHref {
        href: make(&(page + 1).to_string(), &page_size_str),
    });
    let previous = (page > 1).then(|| CapabilityLinkHref {
        href: make(&(page - 1).to_string(), &page_size_str),
    });
    CapabilityCollectionLinks {
        self_link,
        jump_to,
        change_size,
        next,
        previous,
    }
}

async fn capabilities_list_get(
    State(state): State<AppState>,
    Query(query): Query<CapabilityListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let params = ListQueryParams {
        offset: query.offset.clone(),
        page_size: query.page_size.clone(),
        filters: query.filters.clone(),
        sort_by: query.sort_by.clone(),
        group_by: None,
    };
    match state
        .service
        .capabilities_list_view(&user, params, query.select.as_deref())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            match view.select {
                CapabilitySelect::Total => spaced_json_response(
                    StatusCode::OK,
                    &CapabilityTotalHal { total: view.total },
                    SUCCESS_CACHE_CONTROL,
                ),
                CapabilitySelect::ElementsId => {
                    let elements = view
                        .elements
                        .into_iter()
                        .map(|element| CapabilityIdHal { id: element.id })
                        .collect();
                    spaced_json_response(
                        StatusCode::OK,
                        &CapabilityOnlyEmbeddedHal {
                            embedded: CapabilityElementsIdHal { elements },
                        },
                        SUCCESS_CACHE_CONTROL,
                    )
                }
                CapabilitySelect::Star => {
                    let count = view.elements.len();
                    let links = capability_collection_links(
                        &format!("{api_root}/capabilities"),
                        &view.filters_json,
                        view.page,
                        view.page_size,
                        view.total,
                        view.sort_json.as_deref(),
                        "*",
                    );
                    let payload = CapabilityCollectionHal {
                        type_: "Collection",
                        count,
                        total: view.total,
                        links,
                        offset: view.page,
                        page_size: view.page_size,
                        embedded: None,
                    };
                    spaced_json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
                }
                CapabilitySelect::Default => {
                    let elements: Vec<CapabilityElementHal> = view
                        .elements
                        .into_iter()
                        .map(|element| capability_element_hal(element, &api_root))
                        .collect();
                    let count = elements.len();
                    let links = capability_collection_links(
                        &format!("{api_root}/capabilities"),
                        &view.filters_json,
                        view.page,
                        view.page_size,
                        view.total,
                        view.sort_json.as_deref(),
                        "*,elements/*",
                    );
                    let payload = CapabilityCollectionHal {
                        type_: "Collection",
                        count,
                        total: view.total,
                        links,
                        offset: view.page,
                        page_size: view.page_size,
                        embedded: Some(CapabilityEmbeddedHal { elements }),
                    };
                    spaced_json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
                }
            }
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn capability_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.capability_detail_view(&user, &id).await {
        Ok(view) => spaced_json_response(
            StatusCode::OK,
            &capability_element_hal(view, &state.config.api_v3_root()),
            SUCCESS_CACHE_CONTROL,
        ),
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn work_package_activities_emoji_reactions_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(work_package_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::not_found_with(
                "The work package you are looking for cannot be found or has been deleted.",
            ),
            &locale,
            None,
        );
    };
    match state
        .service
        .work_package_activities_emoji_reactions_view(&user, work_package_id)
        .await
    {
        Ok(()) => {
            let api_root = state.config.api_v3_root();
            let payload = EmptyCollectionHal {
                type_: "Collection",
                total: 0,
                count: 0,
                embedded: EmptyEmbeddedElements {
                    elements: Vec::new(),
                },
                links: CollectionLinks {
                    self_link: HalLink::new(format!(
                        "{api_root}/work_packages/{work_package_id}/activities_emoji_reactions"
                    )),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn versions_schema_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let locale = resolve_locale(None, &headers, &state.config);
    error_response(
        &state.config,
        &ApiError::missing_permission(),
        &locale,
        None,
    )
}

async fn repository_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user_without_service_desc(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    if id.parse::<i64>().is_err() {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    }
    error_response_without_service_desc(&state.config, &ApiError::not_found(), &locale)
}

async fn repository_merge_request_pipelines_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user_without_service_desc(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    if id.parse::<i64>().is_err() {
        return error_response_without_service_desc(
            &state.config,
            &ApiError::bad_request("Bad request: id is invalid"),
            &locale,
        );
    }
    error_response_without_service_desc(&state.config, &ApiError::not_found(), &locale)
}

async fn work_package_repository_subresource_response(
    state: AppState,
    id: String,
    headers: HeaderMap,
    suffix: &str,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(work_package_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::not_found_with(
                "The work package you are looking for cannot be found or has been deleted.",
            ),
            &locale,
            None,
        );
    };
    match state
        .service
        .work_package_repository_subresource_view(&user, work_package_id)
        .await
    {
        Ok(()) => {
            let api_root = state.config.api_v3_root();
            let payload = EmptyCollectionHal {
                type_: "Collection",
                total: 0,
                count: 0,
                embedded: EmptyEmbeddedElements {
                    elements: Vec::new(),
                },
                links: CollectionLinks {
                    self_link: HalLink::new(format!(
                        "{api_root}/work_packages/{work_package_id}/{suffix}"
                    )),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn work_package_repository_branches_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    work_package_repository_subresource_response(state, id, headers, "repository_branches").await
}

async fn work_package_repository_commits_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    work_package_repository_subresource_response(state, id, headers, "repository_commits").await
}

async fn work_package_repository_issues_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    work_package_repository_subresource_response(state, id, headers, "repository_issues").await
}

async fn work_package_repository_merge_requests_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    work_package_repository_subresource_response(state, id, headers, "repository_merge_requests")
        .await
}

fn skip_json_string(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    let mut escaped = false;
    while i < bytes.len() {
        let ch = bytes[i];
        if escaped {
            escaped = false;
        } else if ch == b'\\' {
            escaped = true;
        } else if ch == b'"' {
            return i + 1;
        }
        i += 1;
    }
    i
}

fn skip_json_value(bytes: &[u8], start: usize) -> usize {
    if start >= bytes.len() {
        return start;
    }
    match bytes[start] {
        b'"' => skip_json_string(bytes, start),
        b'{' | b'[' => {
            let mut depth = 0usize;
            let mut i = start;
            let mut in_string = false;
            let mut escaped = false;
            while i < bytes.len() {
                let ch = bytes[i];
                if in_string {
                    if escaped {
                        escaped = false;
                    } else if ch == b'\\' {
                        escaped = true;
                    } else if ch == b'"' {
                        in_string = false;
                    }
                } else if ch == b'"' {
                    in_string = true;
                } else if ch == b'{' || ch == b'[' {
                    depth += 1;
                } else if ch == b'}' || ch == b']' {
                    depth -= 1;
                    if depth == 0 {
                        return i + 1;
                    }
                }
                i += 1;
            }
            i
        }
        _ => {
            let mut i = start;
            while i < bytes.len() && bytes[i] != b',' && bytes[i] != b'}' {
                i += 1;
            }
            i
        }
    }
}

fn remove_inline_json_member(text: &str, name: &str) -> String {
    let needle = format!(",\"{name}\":{{");
    let Some(pos) = text.find(&needle) else {
        return text.to_string();
    };
    let bytes = text.as_bytes();
    let mut i = pos + needle.len();
    let mut depth = 1usize;
    let mut in_string = false;
    let mut escaped = false;
    while i < bytes.len() {
        let ch = bytes[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == b'\\' {
                escaped = true;
            } else if ch == b'"' {
                in_string = false;
            }
        } else if ch == b'"' {
            in_string = true;
        } else if ch == b'{' {
            depth += 1;
        } else if ch == b'}' {
            depth -= 1;
            if depth == 0 {
                i += 1;
                break;
            }
        }
        i += 1;
    }
    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..pos]);
    out.push_str(&text[i..]);
    out
}

fn set_schema_writable_false(template: &str) -> String {
    let bytes = template.as_bytes();
    if bytes.first() != Some(&b'{') {
        return template.to_string();
    }
    let mut out = String::with_capacity(template.len());
    out.push('{');
    let mut cursor = 1usize;
    let mut i = 1usize;
    while i < bytes.len() {
        while i < bytes.len() && matches!(bytes[i], b',' | b' ' | b'\n' | b'\r' | b'\t') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'}' {
            out.push_str(&template[cursor..]);
            return out;
        }
        if bytes[i] != b'"' {
            out.push_str(&template[cursor..]);
            return out;
        }
        let key_start = i;
        let key_end = skip_json_string(bytes, i);
        let key = &template[key_start + 1..key_end - 1];
        let mut colon = key_end;
        while colon < bytes.len() && bytes[colon] != b':' {
            colon += 1;
        }
        let mut value_start = colon + 1;
        while value_start < bytes.len()
            && matches!(bytes[value_start], b' ' | b'\n' | b'\r' | b'\t')
        {
            value_start += 1;
        }
        let value_end = skip_json_value(bytes, value_start);
        out.push_str(&template[cursor..key_start]);
        let mut member = template[key_start..value_end].to_string();
        if bytes.get(value_start) == Some(&b'{') && key != "remainingTime" && key != "parent" {
            member = member.replace("\"writable\":true", "\"writable\":false");
        }
        out.push_str(&member);
        cursor = value_end;
        i = value_end;
    }
    out.push_str(&template[cursor..]);
    out
}

fn schema_without_edit(template: &str, has_query_group: bool, can_view_sprints: bool) -> String {
    let mut body = template.to_string();
    if has_query_group {
        for name in [
            "star",
            "updateImmediately",
            "updateOrderedWorkPackages",
            "delete",
        ] {
            body = remove_inline_json_member(&body, name);
        }
        if !can_view_sprints {
            body = body.replace(
                ",{\"href\":\"/api/v3/queries/sort_bys/sprint-asc\",\"title\":\"Sprint (Ascending)\"}",
                "",
            );
            body = body.replace(
                ",{\"href\":\"/api/v3/queries/columns/sprint\",\"title\":\"Sprint\"}",
                "",
            );
        }
    }
    set_schema_writable_false(&body)
}

fn work_package_schema_body(view: &WorkPackageSchemaView, api_root: &str) -> String {
    let template = match (view.profile, view.kind) {
        (SchemaProfile::CostsBudgets, SchemaTypeKind::Normal) => {
            wp_schema_bodies::WP_SCHEMA_COSTS_BUDGETS_NORMAL
        }
        (SchemaProfile::CostsBudgets, SchemaTypeKind::Milestone) => {
            wp_schema_bodies::WP_SCHEMA_COSTS_BUDGETS_MILESTONE
        }
        (SchemaProfile::CostsBudgets, SchemaTypeKind::Epic) => {
            wp_schema_bodies::WP_SCHEMA_COSTS_BUDGETS_EPIC
        }
        (SchemaProfile::CostsBudgets, SchemaTypeKind::UserStory) => {
            wp_schema_bodies::WP_SCHEMA_COSTS_BUDGETS_USER_STORY
        }
        (SchemaProfile::CostsBudgets, SchemaTypeKind::Bug) => {
            wp_schema_bodies::WP_SCHEMA_COSTS_BUDGETS_BUG
        }
        (SchemaProfile::Backlogs, SchemaTypeKind::Normal) => {
            wp_schema_bodies::WP_SCHEMA_BACKLOGS_NORMAL
        }
        (SchemaProfile::Backlogs, SchemaTypeKind::Milestone) => {
            wp_schema_bodies::WP_SCHEMA_BACKLOGS_MILESTONE
        }
        (SchemaProfile::Backlogs, SchemaTypeKind::Epic) => {
            wp_schema_bodies::WP_SCHEMA_BACKLOGS_EPIC
        }
        (SchemaProfile::Backlogs, SchemaTypeKind::UserStory) => {
            wp_schema_bodies::WP_SCHEMA_BACKLOGS_USER_STORY
        }
        (SchemaProfile::Backlogs, SchemaTypeKind::Bug) => wp_schema_bodies::WP_SCHEMA_BACKLOGS_BUG,
        (SchemaProfile::Base, SchemaTypeKind::Normal) => wp_schema_bodies::WP_SCHEMA_BASE_NORMAL,
        (SchemaProfile::Base, SchemaTypeKind::Milestone) => {
            wp_schema_bodies::WP_SCHEMA_BASE_MILESTONE
        }
        (SchemaProfile::Base, SchemaTypeKind::Epic) => wp_schema_bodies::WP_SCHEMA_BASE_EPIC,
        (SchemaProfile::Base, SchemaTypeKind::UserStory) => {
            wp_schema_bodies::WP_SCHEMA_BASE_USER_STORY
        }
        (SchemaProfile::Base, SchemaTypeKind::Bug) => wp_schema_bodies::WP_SCHEMA_BASE_BUG,
    };
    let ident = format!("{}-{}", view.project_id, view.type_id);
    let mut body = template
        .replace("@API_ROOT@", api_root)
        .replace("@IDENT@", &ident);
    if !view.editor {
        let has_query_group = matches!(view.kind, SchemaTypeKind::Epic | SchemaTypeKind::UserStory);
        body = schema_without_edit(&body, has_query_group, view.can_view_sprints);
    }
    body
}

async fn work_packages_schemas_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let schemas = match state
        .service
        .work_package_schema_collection_view(&user, query.filters.as_deref())
        .await
    {
        Ok(schemas) => schemas,
        Err(error) => return error_response(&state.config, &error, &locale, None),
    };
    let api_root = state.config.api_v3_root();
    let elements: Vec<String> = schemas
        .iter()
        .map(|schema| work_package_schema_body(schema, &api_root))
        .collect();
    let count = elements.len();
    let filters_raw = query.filters.as_deref().unwrap_or("");
    let self_href = format!(
        "{api_root}/work_packages/schemas?filters={}",
        encode_query_component(filters_raw)
    );
    let body = format!(
        "{{\"_type\":\"Collection\",\"total\":{count},\"count\":{count},\"_embedded\":{{\"elements\":[{}]}},\"_links\":{{\"self\":{{\"href\":\"{self_href}\"}}}}}}",
        elements.join(",")
    );
    raw_json_response(body, SUCCESS_CACHE_CONTROL, true)
}

async fn work_package_schema_get(
    State(state): State<AppState>,
    Path(identifier): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Some((project_part, type_part)) = identifier.split_once('-') else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    let (Ok(project_id), Ok(type_id)) = (project_part.parse::<i64>(), type_part.parse::<i64>())
    else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state
        .service
        .work_package_schema_view(&user, project_id, type_id)
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            raw_json_response(
                work_package_schema_body(&view, &api_root),
                ERROR_CACHE_CONTROL,
                true,
            )
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn actions_list_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .actions_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let base_path = format!("{}/actions", state.config.api_v3_root());
            if let Some(response) = actions_collection_select_response(
                &view.elements,
                view.total,
                view.page,
                view.page_size,
                &view.filters_json,
                raw_query.as_deref(),
                &base_path,
                &state.config,
                &locale,
            ) {
                return response;
            }
            let api_root = state.config.api_v3_root();
            let base = format!("{api_root}/actions");
            let make = |offset: &str, size: &str| {
                format!(
                    "{base}?filters={}&offset={}&pageSize={}&select=%2A%2Celements%2F%2A",
                    encode_query_component(&view.filters_json),
                    encode_query_component(offset),
                    encode_query_component(size)
                )
            };
            let page_str = view.page.to_string();
            let page_size_str = view.page_size.to_string();
            let next = (view.page.saturating_mul(view.page_size) < view.total).then(|| {
                HalLink::new(make(
                    &(view.page + 1).to_string(),
                    &view.page_size.to_string(),
                ))
            });
            let previous = (view.page > 1).then(|| {
                HalLink::new(make(
                    &(view.page - 1).to_string(),
                    &view.page_size.to_string(),
                ))
            });
            let elements: Vec<ActionHal> = view
                .elements
                .into_iter()
                .map(|element| {
                    let href = format!("{api_root}/actions/{}", element.id);
                    ActionHal {
                        id: element.id,
                        type_: "Action",
                        links: ActionLinks {
                            self_link: HalLink::new(href),
                        },
                    }
                })
                .collect();
            let payload = ActionCollectionHal {
                type_: "Collection",
                count: elements.len(),
                total: view.total,
                links: ActionCollectionLinks {
                    self_link: HalLink::new(make(&page_str, &page_size_str)),
                    jump_to: TemplatedLink {
                        href: make("{offset}", &page_size_str),
                        templated: true,
                    },
                    change_size: TemplatedLink {
                        href: make(&page_str, "{size}"),
                        templated: true,
                    },
                    next,
                    previous,
                },
                offset: view.page,
                page_size: view.page_size,
                embedded: EmbeddedActions { elements },
            };
            spaced_json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn action_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.action_detail_view(&user, &id).await {
        Ok(view) => {
            let payload = ActionHal {
                id: view.id.clone(),
                type_: "Action",
                links: ActionLinks {
                    self_link: HalLink::new(format!(
                        "{}/actions/{}",
                        state.config.api_v3_root(),
                        view.id
                    )),
                },
            };
            spaced_json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn value_schema_get(
    State(state): State<AppState>,
    Path(property): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.value_schema_view(&property) {
        Ok(view) => {
            let payload = value_schema_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn reminders_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let _user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let api_root = state.config.api_v3_root();
    let base = format!("{api_root}/reminders");
    let payload = EmptyOffsetCollectionHal {
        type_: "Collection",
        total: 0,
        count: 0,
        page_size: 30,
        offset: 1,
        embedded: EmptyEmbeddedElements {
            elements: Vec::new(),
        },
        links: OffsetCollectionLinks {
            self_link: HalLink::new(format!("{base}?offset=1&pageSize=30")),
            jump_to: TemplatedLink {
                href: format!("{base}?offset=%7Boffset%7D&pageSize=30"),
                templated: true,
            },
            change_size: TemplatedLink {
                href: format!("{base}?offset=1&pageSize=%7Bsize%7D"),
                templated: true,
            },
            previous: None,
            next: None,
            representations: None,
        },
    };
    json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
}

async fn notifications_list_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .notifications_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let base_path = format!("{}/notifications", state.config.api_v3_root());
            if let Some(response) = notification_collection_select_response(
                view.page,
                view.page_size,
                &view.filters_json,
                view.sort_json.as_deref(),
                raw_query.as_deref(),
                &base_path,
                &state.config,
                &locale,
            ) {
                return response;
            }
            let api_root = state.config.api_v3_root();
            let base = format!("{api_root}/notifications");
            let payload = EmptyOffsetCollectionHal {
                type_: "Collection",
                total: 0,
                count: 0,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmptyEmbeddedElements {
                    elements: Vec::new(),
                },
                links: collection_links(
                    &base,
                    &view.filters_json,
                    view.page,
                    view.page_size,
                    0,
                    view.sort_json.as_deref(),
                    None,
                ),
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn notifications_detail_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    error_response(&state.config, &ApiError::not_found(), &locale, None)
}

async fn my_preferences_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let _user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let url = format!("{}/users/me/preferences", state.config.api_v3_root());
    let body = format!("This resource has been moved permanently to {url}.");
    Response::builder()
        .status(StatusCode::MOVED_PERMANENTLY)
        .header(header::CONTENT_TYPE, "text/plain")
        .header(header::CACHE_CONTROL, ERROR_CACHE_CONTROL)
        .header(header::VARY, VARY_VALUE)
        .header("x-content-type-options", "nosniff")
        .header("x-frame-options", "SAMEORIGIN")
        .header("content-security-policy", BASELINE_CSP)
        .header(header::LINK, SERVICE_DESC_LINK)
        .header(header::LOCATION, url)
        .body(Body::from(body))
        .unwrap_or_else(|_| Response::new(Body::empty()))
}

async fn query_available_projects_get(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.query_available_projects_view(&user).await {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let elements: Vec<ProjectHal> = view
                .elements
                .into_iter()
                .map(|element| project_hal_inner(element, &api_root, false))
                .collect();
            let count = elements.len();
            let base = format!("{api_root}/queries/available_projects");
            let query = "offset=1&pageSize=30";
            let export_base = format!("{}/projects", state.config.url_root);
            let payload = QueryAvailableProjectsHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: 30,
                offset: 1,
                embedded: EmbeddedProjects { elements },
                links: QueryAvailableProjectsLinks {
                    self_link: HalLink::new(format!("{base}?{query}")),
                    jump_to: TemplatedLink {
                        href: format!("{base}?offset=%7Boffset%7D&pageSize=30"),
                        templated: true,
                    },
                    change_size: TemplatedLink {
                        href: format!("{base}?offset=1&pageSize=%7Bsize%7D"),
                        templated: true,
                    },
                    representations: vec![
                        RepresentationLink {
                            href: format!("{export_base}.csv?{query}"),
                            identifier: "csv",
                            rel_type: "text/csv",
                            title: "CSV",
                        },
                        RepresentationLink {
                            href: format!("{export_base}.xls?{query}"),
                            identifier: "xls",
                            rel_type: "application/vnd.ms-excel",
                            title: "XLS",
                        },
                    ],
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn time_entries_list_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user_without_service_desc(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .time_entries_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let base = format!("{api_root}/time_entries");
            let filters_json = view.filters_json;
            let sort_json = view.sort_json;
            let page_str = view.page.to_string();
            let size_str = view.page_size.to_string();
            let make = |offset: &str, size: &str| {
                format!(
                    "{base}?{}",
                    collection_query(&filters_json, offset, size, sort_json.as_deref())
                )
            };
            let self_link = HalLink::new(make(&page_str, &size_str));
            let jump_to = TemplatedLink {
                href: make("{offset}", &size_str),
                templated: true,
            };
            let change_size = TemplatedLink {
                href: make(&page_str, "{size}"),
                templated: true,
            };
            let previous = (view.page > 1)
                .then(|| HalLink::new(make(&(view.page - 1).to_string(), &size_str)));
            let next = (view.page.saturating_mul(view.page_size) < view.total)
                .then(|| HalLink::new(make(&(view.page + 1).to_string(), &size_str)));
            let create_time_entry = view.can_create.then(|| HalLink {
                href: format!("{api_root}/time_entries/form"),
                title: None,
                rel_type: None,
                method: Some("post".to_string()),
            });
            let create_time_entry_immediately = view.can_create.then(|| HalLink {
                href: base.clone(),
                title: None,
                rel_type: None,
                method: Some("post".to_string()),
            });
            let payload = TimeEntryCollectionHal {
                type_: "Collection",
                total: view.total,
                count: 0,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmptyEmbeddedElements {
                    elements: Vec::new(),
                },
                links: TimeEntryCollectionLinks {
                    self_link,
                    jump_to,
                    change_size,
                    previous,
                    next,
                    create_time_entry,
                    create_time_entry_immediately,
                },
            };
            json_response_with_service_desc(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL, false)
        }
        Err(error) => error_response_without_service_desc(&state.config, &error, &locale),
    }
}

async fn time_entries_available_projects_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .time_entries_available_projects_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let filters_json = view.filters_json;
            let sort_json = view.sort_json;
            let elements: Vec<ProjectHal> = view
                .elements
                .into_iter()
                .map(|element| project_hal_inner(element, &api_root, false))
                .collect();
            let count = elements.len();
            let representations_base = format!("{}/projects", state.config.url_root);
            let links = collection_links(
                &format!("{api_root}/projects"),
                &filters_json,
                view.page,
                view.page_size,
                view.total,
                sort_json.as_deref(),
                Some(&representations_base),
            );
            let payload = ProjectCollectionPageHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedProjects { elements },
                links,
            };
            json_response_with_service_desc(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL, false)
        }
        Err(error) => error_response_without_service_desc(&state.config, &error, &locale),
    }
}

async fn time_entries_activity_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.time_entries_activity_view(&user, &id).await {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let TimeEntriesActivityView {
                id,
                name,
                position,
                is_default,
                projects,
            } = view;
            let project_links: Vec<TimeEntriesActivityProjectLink> = projects
                .iter()
                .map(|project| TimeEntriesActivityProjectLink {
                    href: format!(
                        "{api_root}/projects/{}",
                        project
                            .identifier
                            .clone()
                            .unwrap_or_else(|| project.id.to_string())
                    ),
                    title: project.name.clone().unwrap_or_default(),
                })
                .collect();
            let project_hal: Vec<ProjectHal> = projects
                .into_iter()
                .map(|project| project_hal_inner(project, &api_root, false))
                .collect();
            let payload = TimeEntriesActivityHal {
                type_: "TimeEntriesActivity",
                id,
                name: name.clone(),
                position,
                is_default,
                embedded: EmbeddedTimeEntriesActivityProjects {
                    projects: project_hal,
                },
                links: TimeEntriesActivityLinks {
                    self_link: HalLink {
                        href: format!("{api_root}/time_entries/activities/{id}"),
                        title: Some(name),
                        rel_type: None,
                        method: None,
                    },
                    projects: project_links,
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn users_list_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .users_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let base_path = format!("{}/users", state.config.api_v3_root());
            if let Some(response) = user_collection_select_response(
                &view.elements,
                view.total,
                view.page,
                view.page_size,
                &view.filters_json,
                view.sort_json.as_deref(),
                raw_query.as_deref(),
                &base_path,
                false,
                &state.config,
                &locale,
            ) {
                return response;
            }
            let api_root = state.config.api_v3_root();
            let filters_json = view.filters_json;
            let sort_json = view.sort_json;
            let elements: Vec<UserHal> = view
                .elements
                .into_iter()
                .map(|element| user_hal(element, &api_root))
                .collect();
            let count = elements.len();
            let links = collection_links(
                &format!("{api_root}/users"),
                &filters_json,
                view.page,
                view.page_size,
                view.total,
                sort_json.as_deref(),
                None,
            );
            let payload = UserCollectionPageHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedUsers { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn projects_list_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .projects_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let select_base = format!("{}/projects", state.config.api_v3_root());
            if let Some(response) = project_collection_select_response(
                &view,
                raw_query.as_deref(),
                &select_base,
                "Project",
                &state.config,
                &locale,
            ) {
                return response;
            }
            let api_root = state.config.api_v3_root();
            let filters_json = view.filters_json;
            let sort_json = view.sort_json;
            let elements: Vec<ProjectHal> = view
                .elements
                .into_iter()
                .map(|element| project_hal_inner(element, &api_root, false))
                .collect();
            let count = elements.len();
            let representations_base = format!("{}/projects", state.config.url_root);
            let links = collection_links(
                &format!("{api_root}/projects"),
                &filters_json,
                view.page,
                view.page_size,
                view.total,
                sort_json.as_deref(),
                Some(&representations_base),
            );
            let payload = ProjectCollectionPageHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedProjects { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn work_packages_available_projects_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .work_packages_available_projects_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let select_base = format!(
                "{}/work_packages/available_projects",
                state.config.api_v3_root()
            );
            if let Some(response) = project_collection_select_response(
                &view,
                raw_query.as_deref(),
                &select_base,
                "Project",
                &state.config,
                &locale,
            ) {
                return response;
            }
            let api_root = state.config.api_v3_root();
            let filters_json = view.filters_json;
            let sort_json = view.sort_json;
            let elements: Vec<ProjectHal> = view
                .elements
                .into_iter()
                .map(|element| project_hal_inner(element, &api_root, false))
                .collect();
            let count = elements.len();
            let representations_base = format!("{}/projects", state.config.url_root);
            let base_path = format!("{api_root}/work_packages/available_projects");
            let links = collection_links(
                &base_path,
                &filters_json,
                view.page,
                view.page_size,
                view.total,
                sort_json.as_deref(),
                Some(&representations_base),
            );
            let payload = ProjectCollectionPageHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedProjects { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn work_package_available_projects_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ListQueryRaw>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(work_package_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::not_found_with(
                "The work package you are looking for cannot be found or has been deleted.",
            ),
            &locale,
            None,
        );
    };
    match state
        .service
        .work_package_available_projects_on_edit_view(&user, work_package_id, query.into_params())
        .await
    {
        Ok(view) => {
            let select_base = format!(
                "{}/work_packages/{work_package_id}/available_projects",
                state.config.api_v3_root()
            );
            if let Some(response) = project_collection_select_response(
                &view,
                raw_query.as_deref(),
                &select_base,
                "Project",
                &state.config,
                &locale,
            ) {
                return response;
            }
            let api_root = state.config.api_v3_root();
            let filters_json = view.filters_json;
            let sort_json = view.sort_json;
            let elements: Vec<ProjectHal> = view
                .elements
                .into_iter()
                .map(|element| project_hal_inner(element, &api_root, false))
                .collect();
            let count = elements.len();
            let representations_base = format!("{}/projects", state.config.url_root);
            let base_path =
                format!("{api_root}/work_packages/{work_package_id}/available_projects");
            let links = collection_links(
                &base_path,
                &filters_json,
                view.page,
                view.page_size,
                view.total,
                sort_json.as_deref(),
                Some(&representations_base),
            );
            let payload = ProjectCollectionPageHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedProjects { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn memberships_available_projects_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .memberships_available_projects_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let filters_json = view.filters_json;
            let sort_json = view.sort_json;
            let elements: Vec<ProjectHal> = view
                .elements
                .into_iter()
                .map(|element| project_hal_inner(element, &api_root, false))
                .collect();
            let count = elements.len();
            let representations_base = format!("{}/projects", state.config.url_root);
            let links = collection_links(
                &format!("{api_root}/projects"),
                &filters_json,
                view.page,
                view.page_size,
                view.total,
                sort_json.as_deref(),
                Some(&representations_base),
            );
            let payload = ProjectCollectionPageHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedProjects { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn versions_available_projects_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .versions_available_projects_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let filters_json = view.filters_json;
            let sort_json = view.sort_json;
            let elements: Vec<ProjectHal> = view
                .elements
                .into_iter()
                .map(|element| project_hal_inner(element, &api_root, false))
                .collect();
            let count = elements.len();
            let representations_base = format!("{}/projects", state.config.url_root);
            let links = collection_links(
                &format!("{api_root}/projects"),
                &filters_json,
                view.page,
                view.page_size,
                view.total,
                sort_json.as_deref(),
                Some(&representations_base),
            );
            let payload = ProjectCollectionPageHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedProjects { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn projects_available_parent_projects_get(
    State(state): State<AppState>,
    Query(query): Query<AvailableParentsQueryRaw>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let (params, of, workspace_type) = query.into_parts();
    match state
        .service
        .projects_available_parent_projects_view(
            &user,
            params,
            of.as_deref(),
            workspace_type.as_deref(),
        )
        .await
    {
        Ok(view) => {
            let select_base = format!("{}/projects", state.config.api_v3_root());
            if let Some(response) = project_collection_select_response(
                &view,
                raw_query.as_deref(),
                &select_base,
                "Project",
                &state.config,
                &locale,
            ) {
                return response;
            }
            let api_root = state.config.api_v3_root();
            let filters_json = view.filters_json;
            let sort_json = view.sort_json;
            let elements: Vec<ProjectHal> = view
                .elements
                .into_iter()
                .map(|element| project_hal_inner(element, &api_root, false))
                .collect();
            let count = elements.len();
            let representations_base = format!("{}/projects", state.config.url_root);
            let links = collection_links(
                &format!("{api_root}/projects"),
                &filters_json,
                view.page,
                view.page_size,
                view.total,
                sort_json.as_deref(),
                Some(&representations_base),
            );
            let payload = ProjectCollectionPageHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedProjects { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn groups_list_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .groups_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let compact: Vec<(i64, String)> = view
                .elements
                .iter()
                .map(|element| (element.id, element.name.clone()))
                .collect();
            let base_path = format!("{}/groups", state.config.api_v3_root());
            if let Some(response) = named_principal_collection_select_response(
                &compact,
                "Group",
                "groups",
                view.total,
                view.page,
                view.page_size,
                &view.filters_json,
                view.sort_json.as_deref(),
                raw_query.as_deref(),
                &base_path,
                &state.config,
                &locale,
            ) {
                return response;
            }
            let api_root = state.config.api_v3_root();
            let filters_json = view.filters_json;
            let sort_json = view.sort_json;
            let elements: Vec<GroupHal> = view
                .elements
                .into_iter()
                .map(|element| group_hal(element, &api_root))
                .collect();
            let count = elements.len();
            let links = collection_links(
                &format!("{api_root}/groups"),
                &filters_json,
                view.page,
                view.page_size,
                view.total,
                sort_json.as_deref(),
                None,
            );
            let payload = GroupCollectionPageHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedGroups { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn group_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state.service.group_detail_view(&user, parsed_id).await {
        Ok(view) => {
            let payload = group_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn placeholder_users_list_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .placeholder_users_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let compact: Vec<(i64, String)> = view
                .elements
                .iter()
                .map(|element| (element.id, element.name.clone()))
                .collect();
            let base_path = format!("{}/placeholder_users", state.config.api_v3_root());
            if let Some(response) = named_principal_collection_select_response(
                &compact,
                "PlaceholderUser",
                "placeholder_users",
                view.total,
                view.page,
                view.page_size,
                &view.filters_json,
                view.sort_json.as_deref(),
                raw_query.as_deref(),
                &base_path,
                &state.config,
                &locale,
            ) {
                return response;
            }
            let api_root = state.config.api_v3_root();
            let filters_json = view.filters_json;
            let sort_json = view.sort_json;
            let elements: Vec<PlaceholderUserHal> = view
                .elements
                .into_iter()
                .map(|element| placeholder_user_hal(element, &api_root))
                .collect();
            let count = elements.len();
            let links = collection_links(
                &format!("{api_root}/placeholder_users"),
                &filters_json,
                view.page,
                view.page_size,
                view.total,
                sort_json.as_deref(),
                None,
            );
            let payload = PlaceholderUserCollectionPageHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedPlaceholderUsers { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn placeholder_user_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state
        .service
        .placeholder_user_detail_view(&user, parsed_id)
        .await
    {
        Ok(view) => {
            let payload = placeholder_user_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn queries_list_get(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ListQueryRaw>,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let params = query.into_params();
    let offset = params.offset.clone();
    let page_size = params.page_size.clone();
    match state.service.queries_list_view(&user, params).await {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let url_root = state.config.url_root.clone();
            let mut query_parts: Vec<String> = Vec::new();
            if let Some(filters_json) = &view.filters_json {
                query_parts.push(format!("filters={}", encode_query_component(filters_json)));
            }
            if let Some(offset) = offset.as_deref() {
                if !offset.is_empty() {
                    query_parts.push(format!("offset={}", encode_query_component(offset)));
                }
            }
            if let Some(page_size) = page_size.as_deref() {
                if !page_size.is_empty() {
                    query_parts.push(format!("pageSize={}", encode_query_component(page_size)));
                }
            }
            let self_href = if query_parts.is_empty() {
                format!("{api_root}/queries")
            } else {
                format!("{api_root}/queries?{}", query_parts.join("&"))
            };
            let elements: Vec<QueryDetailHal> = view
                .elements
                .into_iter()
                .map(|view| query_detail_hal(view, &api_root, &url_root, false, ""))
                .collect();
            let count = elements.len();
            let payload = QueryCollectionHal {
                type_: "Collection",
                total: count,
                count,
                embedded: QueryCollectionEmbeddedHal { elements },
                links: QueryCollectionLinksHal {
                    self_link: HalLink::new(self_href),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn query_default_get(
    State(state): State<AppState>,
    Query(query): Query<WorkPackageCollectionQueryRaw>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let (columns, highlighted) = match parse_collection_column_params(raw_query.as_deref()) {
        CollectionColumnParams::Parsed {
            columns,
            highlighted,
        } => (columns, highlighted),
        CollectionColumnParams::PlainColumns => {
            return error_response(&state.config, &ApiError::internal(), &locale, None);
        }
        CollectionColumnParams::BadQuery => {
            return collection_query_bad_request_response();
        }
    };
    let self_props = query_detail_self_props(raw_query.as_deref());
    let mut params = query.into_params(20);
    params.columns = columns;
    params.highlighted_attributes = highlighted;
    match state.service.query_default_view(&user, None, params).await {
        Ok(view) => {
            let payload = query_default_hal(
                view,
                &state.config.api_v3_root(),
                &state.config.url_root,
                &self_props,
            );
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn workspace_query_default_get(
    State(state): State<AppState>,
    Path(workspace_id): Path<String>,
    Query(query): Query<WorkPackageCollectionQueryRaw>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let (columns, highlighted) = match parse_collection_column_params(raw_query.as_deref()) {
        CollectionColumnParams::Parsed {
            columns,
            highlighted,
        } => (columns, highlighted),
        CollectionColumnParams::PlainColumns => {
            return error_response(&state.config, &ApiError::internal(), &locale, None);
        }
        CollectionColumnParams::BadQuery => {
            return collection_query_bad_request_response();
        }
    };
    let self_props = query_detail_self_props(raw_query.as_deref());
    let mut params = query.into_params(20);
    params.columns = columns;
    params.highlighted_attributes = highlighted;
    match state
        .service
        .query_default_view(&user, Some(&workspace_id), params)
        .await
    {
        Ok(view) => {
            let payload = query_default_hal(
                view,
                &state.config.api_v3_root(),
                &state.config.url_root,
                &self_props,
            );
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn work_packages_collection_get(
    State(state): State<AppState>,
    Query(query): Query<WorkPackageCollectionQueryRaw>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let mut params = query.into_params(20);
    params.apply_valid_subset = params
        .valid_subset
        .as_deref()
        .map(str::trim)
        .is_some_and(|value| !value.is_empty());
    let (columns, highlighted) = match parse_collection_column_params(raw_query.as_deref()) {
        CollectionColumnParams::Parsed {
            columns,
            highlighted,
        } => (columns, highlighted),
        CollectionColumnParams::PlainColumns => {
            return error_response(&state.config, &ApiError::internal(), &locale, None);
        }
        CollectionColumnParams::BadQuery => {
            return collection_query_bad_request_response();
        }
    };
    params.columns = columns;
    params.highlighted_attributes = highlighted;
    match state
        .service
        .work_package_collection_view(&user, None, params)
        .await
    {
        Ok(view) => {
            work_package_collection_response(view, raw_query.as_deref(), &state.config, &locale)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn workspace_work_packages_get(
    State(state): State<AppState>,
    Path(workspace_id): Path<String>,
    Query(query): Query<WorkPackageCollectionQueryRaw>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let mut params = query.into_params(20);
    params.apply_valid_subset = params
        .valid_subset
        .as_deref()
        .map(str::trim)
        .is_some_and(|value| !value.is_empty());
    let (columns, highlighted) = match parse_collection_column_params(raw_query.as_deref()) {
        CollectionColumnParams::Parsed {
            columns,
            highlighted,
        } => (columns, highlighted),
        CollectionColumnParams::PlainColumns => {
            return error_response(&state.config, &ApiError::internal(), &locale, None);
        }
        CollectionColumnParams::BadQuery => {
            return collection_query_bad_request_response();
        }
    };
    params.columns = columns;
    params.highlighted_attributes = highlighted;
    match state
        .service
        .work_package_collection_view(&user, Some(&workspace_id), params)
        .await
    {
        Ok(view) => {
            work_package_collection_response(view, raw_query.as_deref(), &state.config, &locale)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn work_package_available_relation_candidates_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<WorkPackageCollectionQueryRaw>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::not_found_with(
                "The work package you are looking for cannot be found or has been deleted.",
            ),
            &locale,
            None,
        );
    };
    let mut params = query.into_candidate_params(parsed_id);
    let (columns, highlighted) = match parse_collection_column_params(raw_query.as_deref()) {
        CollectionColumnParams::Parsed {
            columns,
            highlighted,
        } => (columns, highlighted),
        CollectionColumnParams::PlainColumns => {
            return error_response(&state.config, &ApiError::internal(), &locale, None);
        }
        CollectionColumnParams::BadQuery => {
            return collection_query_bad_request_response();
        }
    };
    params.columns = columns;
    params.highlighted_attributes = highlighted;
    match state
        .service
        .available_relation_candidates_view(&user, parsed_id, params)
        .await
    {
        Ok(view) => {
            work_package_collection_response(view, raw_query.as_deref(), &state.config, &locale)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn work_package_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::not_found_with(
                "The work package you are looking for cannot be found or has been deleted.",
            ),
            &locale,
            None,
        );
    };
    match state
        .service
        .work_package_detail_view(&user, parsed_id)
        .await
    {
        Ok(view) => {
            let payload = work_package_hal(view, &state.config.api_v3_root(), true);
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn work_package_relations_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::not_found_with(
                "The work package you are looking for cannot be found or has been deleted.",
            ),
            &locale,
            None,
        );
    };
    if let Err(error) = state
        .service
        .ensure_visible_work_package(&user, parsed_id)
        .await
    {
        return error_response(&state.config, &error, &locale, None);
    }
    let api_root = state.config.api_v3_root();
    let filters = format!("[{{\"involved\":{{\"operator\":\"=\",\"values\":[\"{parsed_id}\"]}}}}]");
    let url = format!(
        "{api_root}/relations?filters={}",
        encode_query_component(&filters)
    );
    let body = format!("The requested resource is deprecated and permanently moved to {url}");
    Response::builder()
        .status(StatusCode::PERMANENT_REDIRECT)
        .header(header::CONTENT_TYPE, "text/plain")
        .header(header::CACHE_CONTROL, ERROR_CACHE_CONTROL)
        .header(header::VARY, VARY_VALUE)
        .header("x-content-type-options", "nosniff")
        .header("x-frame-options", "SAMEORIGIN")
        .header("content-security-policy", BASELINE_CSP)
        .header(header::LINK, SERVICE_DESC_LINK)
        .header(header::LOCATION, url)
        .body(Body::from(body))
        .unwrap_or_else(|_| Response::new(Body::empty()))
}

async fn activity_attachments_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::bad_request("Bad request: id is invalid"),
            &locale,
            None,
        );
    };
    if let Err(error) = state
        .service
        .activity_subresource_visible(&user, parsed_id)
        .await
    {
        return error_response(&state.config, &error, &locale, None);
    }
    let api_root = state.config.api_v3_root();
    let payload = ActivitySubCollectionHal {
        type_: "Collection",
        total: 0,
        count: 0,
        embedded: EmptyEmbeddedElements {
            elements: Vec::new(),
        },
        links: CollectionLinks {
            self_link: HalLink::new(format!("{api_root}/activities/{parsed_id}/attachments")),
        },
    };
    json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
}

async fn activity_emoji_reactions_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::bad_request("Bad request: id is invalid"),
            &locale,
            None,
        );
    };
    if let Err(error) = state
        .service
        .activity_subresource_visible(&user, parsed_id)
        .await
    {
        return error_response(&state.config, &error, &locale, None);
    }
    let api_root = state.config.api_v3_root();
    let payload = ActivitySubCollectionHal {
        type_: "Collection",
        total: 0,
        count: 0,
        embedded: EmptyEmbeddedElements {
            elements: Vec::new(),
        },
        links: CollectionLinks {
            self_link: HalLink::new(format!("{api_root}/activities/{parsed_id}/emoji_reactions")),
        },
    };
    json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
}

async fn activity_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state
        .service
        .activity_detail_view(&user, parsed_id, &state.config.url_root)
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let activity = view.activity;
            let links = activity_links(
                &api_root,
                activity.id,
                activity.can_add_attachment,
                activity.work_package_id,
                &activity.work_package_subject,
                activity.user_id,
            );
            let attachments = ActivitySubCollectionHal {
                type_: "Collection",
                total: 0,
                count: 0,
                embedded: EmptyEmbeddedElements {
                    elements: Vec::new(),
                },
                links: CollectionLinks {
                    self_link: HalLink::new(format!(
                        "{api_root}/activities/{}/attachments",
                        activity.id
                    )),
                },
            };
            let emoji_reactions = ActivitySubCollectionHal {
                type_: "Collection",
                total: 0,
                count: 0,
                embedded: EmptyEmbeddedElements {
                    elements: Vec::new(),
                },
                links: CollectionLinks {
                    self_link: HalLink::new(format!(
                        "{api_root}/activities/{}/emoji_reactions",
                        activity.id
                    )),
                },
            };
            let details = activity
                .details
                .into_iter()
                .map(|detail| ActivityDetailHal {
                    format: detail.format,
                    raw: detail.raw,
                    html: detail.html,
                })
                .collect();
            let payload = ActivityHal {
                details,
                embedded: Some(ActivityDetailEmbeddedHal {
                    attachments,
                    work_package: work_package_hal(view.work_package, &api_root, false),
                    emoji_reactions,
                }),
                type_: activity.activity_type,
                id: activity.id,
                comment: ActivityCommentHal {
                    format: "markdown",
                    raw: activity.comment_raw,
                    html: activity.comment_html,
                },
                version: activity.version,
                internal: activity.internal,
                created_at: activity.created_at,
                updated_at: activity.updated_at,
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn work_package_activities_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::not_found_with(
                "The work package you are looking for cannot be found or has been deleted.",
            ),
            &locale,
            None,
        );
    };
    match state
        .service
        .work_package_activities_view(&user, parsed_id, &state.config.url_root)
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let mut elements = Vec::with_capacity(view.elements.len());
            for activity in view.elements {
                let links = activity_links(
                    &api_root,
                    activity.id,
                    activity.can_add_attachment,
                    activity.work_package_id,
                    &activity.work_package_subject,
                    activity.user_id,
                );
                let details = activity
                    .details
                    .into_iter()
                    .map(|detail| ActivityDetailHal {
                        format: detail.format,
                        raw: detail.raw,
                        html: detail.html,
                    })
                    .collect();
                elements.push(ActivityHal {
                    details,
                    embedded: None,
                    type_: activity.activity_type,
                    id: activity.id,
                    comment: ActivityCommentHal {
                        format: "markdown",
                        raw: activity.comment_raw,
                        html: activity.comment_html,
                    },
                    version: activity.version,
                    internal: activity.internal,
                    created_at: activity.created_at,
                    updated_at: activity.updated_at,
                    links,
                });
            }
            let count = elements.len();
            let payload = ActivityCollectionHal {
                type_: "Collection",
                total: count,
                count,
                embedded: EmbeddedActivities { elements },
                links: CollectionLinks {
                    self_link: HalLink::new(format!(
                        "{api_root}/work_packages/{}/activities",
                        view.work_package_id
                    )),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

fn principal_collection_self_href(
    api_root: &str,
    filters_json: &str,
    sort_json: Option<&str>,
) -> String {
    let mut href = format!(
        "{api_root}/principals?filters={}",
        encode_query_component(filters_json)
    );
    if let Some(sort_json) = sort_json {
        href.push_str("&sortBy=");
        href.push_str(&encode_query_component(sort_json));
    }
    href
}

async fn work_package_available_assignees_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::not_found_with(
                "The work package you are looking for cannot be found or has been deleted.",
            ),
            &locale,
            None,
        );
    };
    match state
        .service
        .work_package_available_assignees_view(&user, parsed_id, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let elements: Vec<UserHal> = view
                .elements
                .into_iter()
                .map(|element| user_hal(element, &api_root))
                .collect();
            let count = elements.len();
            let payload = UnpaginatedUserCollectionHal {
                type_: "Collection",
                total: count as i64,
                count,
                embedded: EmbeddedUsers { elements },
                links: CollectionLinks {
                    self_link: HalLink::new(principal_collection_self_href(
                        &api_root,
                        &view.filters_json,
                        view.sort_json.as_deref(),
                    )),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn project_available_assignees_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .project_available_assignees_view(&user, &id, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let elements: Vec<UserHal> = view
                .elements
                .into_iter()
                .map(|element| user_hal(element, &api_root))
                .collect();
            let count = elements.len();
            let payload = UnpaginatedUserCollectionHal {
                type_: "Collection",
                total: count as i64,
                count,
                embedded: EmbeddedUsers { elements },
                links: CollectionLinks {
                    self_link: HalLink::new(principal_collection_self_href(
                        &api_root,
                        &view.filters_json,
                        view.sort_json.as_deref(),
                    )),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn work_package_available_watchers_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ListQueryRaw>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::not_found_with(
                "The work package you are looking for cannot be found or has been deleted.",
            ),
            &locale,
            None,
        );
    };
    match state
        .service
        .work_package_available_watchers_view(&user, parsed_id, query.into_params())
        .await
    {
        Ok(view) => {
            let base_path = format!("{}/users", state.config.api_v3_root());
            if let Some(response) = user_collection_select_response(
                &view.elements,
                view.total,
                view.page,
                view.page_size,
                &view.filters_json,
                view.sort_json.as_deref(),
                raw_query.as_deref(),
                &base_path,
                false,
                &state.config,
                &locale,
            ) {
                return response;
            }
            let api_root = state.config.api_v3_root();
            let elements: Vec<UserHal> = view
                .elements
                .into_iter()
                .map(|element| user_hal(element, &api_root))
                .collect();
            let count = elements.len();
            let links = collection_links(
                &format!("{api_root}/users"),
                &view.filters_json,
                view.page,
                view.page_size,
                view.total,
                view.sort_json.as_deref(),
                None,
            );
            let payload = UserCollectionPageHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedUsers { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn work_package_reminders_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::not_found_with(
                "The work package you are looking for cannot be found or has been deleted.",
            ),
            &locale,
            None,
        );
    };
    match state
        .service
        .work_package_reminders_view(&user, parsed_id)
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let base = format!(
                "{api_root}/work_packages/{}/reminders",
                view.work_package_id
            );
            let payload = WorkPackageReminderCollectionHal {
                type_: "Collection",
                total: 0,
                count: 0,
                page_size: 30,
                offset: 1,
                embedded: EmptyEmbeddedElements {
                    elements: Vec::new(),
                },
                links: OffsetCollectionLinks {
                    self_link: HalLink::new(format!("{base}?offset=1&pageSize=30")),
                    jump_to: TemplatedLink {
                        href: format!("{base}?offset=%7Boffset%7D&pageSize=30"),
                        templated: true,
                    },
                    change_size: TemplatedLink {
                        href: format!("{base}?offset=1&pageSize=%7Bsize%7D"),
                        templated: true,
                    },
                    previous: None,
                    next: None,
                    representations: None,
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn work_package_revisions_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::not_found_with(
                "The work package you are looking for cannot be found or has been deleted.",
            ),
            &locale,
            None,
        );
    };
    match state
        .service
        .work_package_revisions_view(&user, parsed_id)
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let payload = ActivitySubCollectionHal {
                type_: "Collection",
                total: 0,
                count: 0,
                embedded: EmptyEmbeddedElements {
                    elements: Vec::new(),
                },
                links: CollectionLinks {
                    self_link: HalLink::new(format!(
                        "{api_root}/work_packages/{}/revisions",
                        view.work_package_id
                    )),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn time_entry_schema_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.time_entry_schema_view(&user).await {
        Ok(()) => {
            let api_root = state.config.api_v3_root();
            let payload = TimeEntrySchemaHal {
                type_: "Schema",
                dependencies: Vec::new(),
                id: schema_property("Integer", "ID", true, false, false, true, false),
                created_at: schema_property(
                    "DateTime",
                    "Created on",
                    true,
                    false,
                    false,
                    true,
                    false,
                ),
                updated_at: schema_property(
                    "DateTime",
                    "Updated on",
                    true,
                    false,
                    false,
                    true,
                    false,
                ),
                spent_on: schema_property("Date", "Date", true, false, true, true, false),
                start_time: schema_property(
                    "DateTime",
                    "Start time",
                    false,
                    false,
                    false,
                    true,
                    false,
                ),
                end_time: schema_property(
                    "DateTime",
                    "Finish time",
                    true,
                    false,
                    false,
                    true,
                    false,
                ),
                hours: schema_property("Duration", "Hours", true, false, true, true, false),
                comment: schema_property("Formattable", "Comment", false, false, true, true, false),
                ongoing: schema_property("Boolean", "Ongoing", false, false, true, true, false),
                user: schema_property("User", "User", true, false, true, false, true),
                entity: schema_property("Entity", "Logged for", true, false, true, false, true),
                project: schema_property("Project", "Project", false, false, true, false, true),
                activity: schema_property(
                    "TimeEntriesActivity",
                    "Activity",
                    false,
                    true,
                    true,
                    false,
                    true,
                ),
                links: QueryMetadataLinks {
                    self_link: HalLink::new(format!("{api_root}/time_entries/schema")),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn time_entry_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.time_entry_detail_view(&user, &id).await {
        Ok(()) => error_response(&state.config, &ApiError::not_found(), &locale, None),
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn work_package_attachments_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::not_found_with(
                "The work package you are looking for cannot be found or has been deleted.",
            ),
            &locale,
            None,
        );
    };
    match state
        .service
        .work_package_attachments_view(&user, parsed_id)
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let payload = WorkPackageAttachmentCollectionHal {
                type_: "Collection",
                total: view.total,
                count: 0,
                embedded: AttachmentCollectionElements {
                    elements: Vec::new(),
                },
                links: CollectionLinks {
                    self_link: HalLink::new(format!(
                        "{api_root}/work_packages/{}/attachments",
                        view.work_package_id
                    )),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn work_package_watchers_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::not_found_with(
                "The work package you are looking for cannot be found or has been deleted.",
            ),
            &locale,
            None,
        );
    };
    match state
        .service
        .work_package_watchers_view(&user, parsed_id)
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let elements: Vec<UserHal> = view
                .elements
                .into_iter()
                .map(|element| user_hal(element, &api_root))
                .collect();
            let count = elements.len();
            let payload = UnpaginatedUserCollectionHal {
                type_: "Collection",
                total: count as i64,
                count,
                embedded: EmbeddedUsers { elements },
                links: CollectionLinks {
                    self_link: HalLink::new(format!(
                        "{api_root}/work_packages/{}/watchers",
                        view.work_package_id
                    )),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn principals_list_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .principals_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let base_path = format!("{}/principals", state.config.api_v3_root());
            if let Some(response) = user_collection_select_response(
                &view.elements,
                view.total,
                view.page,
                view.page_size,
                &view.filters_json,
                view.sort_json.as_deref(),
                raw_query.as_deref(),
                &base_path,
                true,
                &state.config,
                &locale,
            ) {
                return response;
            }
            let api_root = state.config.api_v3_root();
            let filters_json = view.filters_json;
            let sort_json = view.sort_json;
            let elements: Vec<UserHal> = view
                .elements
                .into_iter()
                .map(|element| user_hal(element, &api_root))
                .collect();
            let count = elements.len();
            let links = collection_links(
                &format!("{api_root}/principals"),
                &filters_json,
                view.page,
                view.page_size,
                view.total,
                sort_json.as_deref(),
                None,
            );
            let payload = UserCollectionPageHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedUsers { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn principal_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state.service.principal_detail_view(&user, parsed_id).await {
        Ok(view) => {
            let payload = user_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn string_objects_get(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    if !query.contains_key("value") {
        return error_response(
            &state.config,
            &ApiError::bad_request("Bad request: value is missing"),
            &locale,
            None,
        );
    }
    with_common_headers(
        Response::builder().status(StatusCode::GONE),
        ERROR_CACHE_CONTROL,
        true,
    )
    .body(Body::from("410"))
    .unwrap_or_else(|_| Response::new(Body::empty()))
}

async fn labels_list_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .labels_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let filters_json = view.filters_json;
            let sort_json = view.sort_json;
            let elements: Vec<LabelHal> = view
                .elements
                .into_iter()
                .map(|element| label_hal(element, &api_root))
                .collect();
            let count = elements.len();
            let links = collection_links(
                &format!("{api_root}/labels"),
                &filters_json,
                view.page,
                view.page_size,
                view.total,
                sort_json.as_deref(),
                None,
            );
            let payload = LabelCollectionPageHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedLabels { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn label_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state.service.label_detail_view(&user, parsed_id).await {
        Ok(view) => {
            let payload = label_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn workspace_labels_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .project_labels_view(&user, &id, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let filters_json = view.filters_json;
            let sort_json = view.sort_json;
            let elements: Vec<LabelHal> = view
                .elements
                .into_iter()
                .map(|element| label_hal(element, &api_root))
                .collect();
            let count = elements.len();
            let links = collection_links(
                &format!("{api_root}/workspaces/{}/labels", view.project_id),
                &filters_json,
                view.page,
                view.page_size,
                view.total,
                sort_json.as_deref(),
                None,
            );
            let payload = LabelCollectionPageHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedLabels { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn relations_list_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .relations_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let filters_json = view.filters_json;
            let sort_json = view.sort_json;
            let elements: Vec<RelationHal> = view
                .elements
                .into_iter()
                .map(|element| relation_hal(element, &api_root))
                .collect();
            let count = elements.len();
            let links = collection_links(
                &format!("{api_root}/relations"),
                &filters_json,
                view.page,
                view.page_size,
                view.total,
                sort_json.as_deref(),
                None,
            );
            let payload = RelationCollectionPageHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedRelations { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn relations_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state.service.relation_detail_view(&user, parsed_id).await {
        Ok(view) => {
            let payload = relation_detail_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn oauth_application_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state.service.oauth_application_view(&user, parsed_id).await {
        Ok(view) => {
            let payload = oauth_application_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn help_texts_list_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.help_texts_list_view(&user).await {
        Ok(views) => {
            let api_root = state.config.api_v3_root();
            let elements: Vec<HelpTextHal> = views
                .into_iter()
                .map(|view| help_text_hal(view, &api_root))
                .collect();
            let total = elements.len();
            let payload = HelpTextCollectionHal {
                type_: "Collection",
                total,
                count: total,
                embedded: EmbeddedHelpTexts { elements },
                links: CollectionLinks {
                    self_link: HalLink::new(format!("{api_root}/help_texts")),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn help_text_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state.service.help_text_detail_view(&user, parsed_id).await {
        Ok(view) => {
            let payload = help_text_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn project_phase_definitions_list_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .phase_definitions_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let filters_json = view.filters_json;
            let sort_json = view.sort_json;
            let elements: Vec<PhaseDefinitionHal> = view
                .elements
                .into_iter()
                .map(|element| phase_definition_hal(element, &api_root))
                .collect();
            let count = elements.len();
            let links = collection_links(
                &format!("{api_root}/project_phase_definitions"),
                &filters_json,
                view.page,
                view.page_size,
                view.total,
                sort_json.as_deref(),
                None,
            );
            let payload = PhaseDefinitionCollectionPageHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedPhaseDefinitions { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn project_phase_definition_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state
        .service
        .phase_definition_detail_view(&user, parsed_id)
        .await
    {
        Ok(view) => {
            let payload = phase_definition_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn project_phase_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state
        .service
        .project_phase_detail_view(&user, parsed_id)
        .await
    {
        Ok(view) => {
            let payload = project_phase_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn memberships_list_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .memberships_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let filters_json = view.filters_json;
            let sort_json = view.sort_json;
            let elements: Vec<MembershipHal> = view
                .elements
                .into_iter()
                .map(|element| membership_hal(element, &api_root))
                .collect();
            let count = elements.len();
            let links = collection_links(
                &format!("{api_root}/memberships"),
                &filters_json,
                view.page,
                view.page_size,
                view.total,
                sort_json.as_deref(),
                None,
            );
            let payload = MembershipCollectionPageHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedMemberships { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn membership_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state.service.membership_detail_view(&user, parsed_id).await {
        Ok(view) => {
            let payload = membership_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn help_text_attachments_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::bad_request("Bad request: id is invalid"),
            &locale,
            None,
        );
    };
    match state
        .service
        .help_text_attachments_view(&user, parsed_id)
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let payload = WorkPackageAttachmentCollectionHal {
                type_: "Collection",
                total: view.total,
                count: 0,
                embedded: AttachmentCollectionElements {
                    elements: Vec::new(),
                },
                links: CollectionLinks {
                    self_link: HalLink::new(format!(
                        "{api_root}/help_texts/{}/attachments",
                        view.help_text_id
                    )),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn wiki_page_attachments_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(
            &state.config,
            &ApiError::bad_request("Bad request: id is invalid"),
            &locale,
            None,
        );
    };
    match state
        .service
        .wiki_page_attachments_view(&user, parsed_id)
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let payload = WorkPackageAttachmentCollectionHal {
                type_: "Collection",
                total: view.total,
                count: 0,
                embedded: AttachmentCollectionElements {
                    elements: Vec::new(),
                },
                links: CollectionLinks {
                    self_link: HalLink::new(format!(
                        "{api_root}/wiki_pages/{}/attachments",
                        view.wiki_page_id
                    )),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn wiki_page_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state.service.wiki_page_detail_view(&user, parsed_id).await {
        Ok(view) => {
            let payload = wiki_page_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn news_list_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .news_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let filters_json = view.filters_json;
            let sort_json = view.sort_json;
            let elements: Vec<NewsHal> = view
                .elements
                .into_iter()
                .map(|element| news_hal(element, &api_root))
                .collect();
            let count = elements.len();
            let links = collection_links(
                &format!("{api_root}/news"),
                &filters_json,
                view.page,
                view.page_size,
                view.total,
                sort_json.as_deref(),
                None,
            );
            let payload = NewsCollectionPageHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedNewsList { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn news_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state.service.news_detail_view(&user, parsed_id).await {
        Ok(view) => {
            let payload = news_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

fn build_filter_schema_collection_body(
    api_root: &str,
    filter_ids: &[String],
    project_id: Option<i64>,
) -> String {
    let elements: Vec<String> = filter_ids
        .iter()
        .filter_map(|id| {
            filter_schema_bodies::filter_schema_template(id)
                .map(|template| template.replace("@API_ROOT@", api_root))
        })
        .collect();
    let count = elements.len();
    let self_href = match project_id {
        Some(project_id) => {
            format!("{api_root}/workspaces/{project_id}/queries/filter_instance_schemas")
        }
        None => format!("{api_root}/queries/filter_instance_schemas"),
    };
    format!(
        "{{\"_type\":\"Collection\",\"total\":{count},\"count\":{count},\"_embedded\":{{\"elements\":[{}]}},\"_links\":{{\"self\":{{\"href\":\"{self_href}\"}}}}}}",
        elements.join(",")
    )
}

fn render_query_schema_body(view: &FilterInstanceSchemasView, api_root: &str) -> String {
    let collection =
        build_filter_schema_collection_body(api_root, &view.filter_ids, view.project_id);
    let (schema_href, filters_href) = match view.project_id {
        Some(project_id) => (
            format!("{api_root}/workspaces/{project_id}/queries/schema"),
            format!("{api_root}/workspaces/{project_id}/queries/filter_instance_schemas"),
        ),
        None => (
            format!("{api_root}/queries/schema"),
            format!("{api_root}/queries/filter_instance_schemas"),
        ),
    };
    filter_schema_bodies::QUERY_SCHEMA_TEMPLATE
        .replace("@FILTERS_SCHEMAS@", &collection)
        .replace("@FILTERS_SCHEMAS_HREF@", &filters_href)
        .replace("@QUERY_SCHEMA_HREF@", &schema_href)
        .replace(
            "@PUBLIC_WRITABLE@",
            if view.public_writable {
                "true"
            } else {
                "false"
            },
        )
}

async fn query_filter_instance_schema_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .query_filter_instance_schema_view(&user, &id)
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let self_link = |name: &str| QueryMetadataLinks {
                self_link: HalLink::new(format!(
                    "{api_root}/queries/filter_instance_schemas/{name}"
                )),
            };
            match view {
                oprs_application::QueryFilterSchemaView::Status => {
                    let dependencies = StatusDepsHal {
                        o: schema_empty_dependency(),
                        to_do: schema_empty_dependency(),
                        in_progress: schema_empty_dependency(),
                        c: schema_empty_dependency(),
                        eq: schema_values_dependency("[]Status"),
                        not: schema_values_dependency("[]Status"),
                        star: schema_empty_dependency(),
                    };
                    let payload = QueryFilterInstanceSchemaHal {
                        type_: "QueryFilterInstanceSchema",
                        dependencies: vec![SchemaDependencyHal {
                            type_: "SchemaDependency",
                            on: "operator",
                            dependencies,
                        }],
                        name: schema_name_property(),
                        filter: schema_filter_property(),
                        operator: schema_operator_property(),
                        links: self_link("status"),
                    };
                    json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
                }
                oprs_application::QueryFilterSchemaView::Assignee => {
                    let dependencies = AssigneeDepsHal {
                        eq: schema_values_dependency("[]User"),
                        not: schema_values_dependency("[]User"),
                        star: schema_empty_dependency(),
                        not_star: schema_empty_dependency(),
                    };
                    let payload = QueryFilterInstanceSchemaHal {
                        type_: "QueryFilterInstanceSchema",
                        dependencies: vec![SchemaDependencyHal {
                            type_: "SchemaDependency",
                            on: "operator",
                            dependencies,
                        }],
                        name: schema_name_property(),
                        filter: schema_filter_property(),
                        operator: schema_operator_property(),
                        links: self_link("assignee"),
                    };
                    json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
                }
                oprs_application::QueryFilterSchemaView::Priority => {
                    let dependencies = PriorityDepsHal {
                        eq: schema_values_dependency("[]Priority"),
                        not: schema_values_dependency("[]Priority"),
                    };
                    let payload = QueryFilterInstanceSchemaHal {
                        type_: "QueryFilterInstanceSchema",
                        dependencies: vec![SchemaDependencyHal {
                            type_: "SchemaDependency",
                            on: "operator",
                            dependencies,
                        }],
                        name: schema_name_property(),
                        filter: schema_filter_property(),
                        operator: schema_operator_property(),
                        links: self_link("priority"),
                    };
                    json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
                }
                oprs_application::QueryFilterSchemaView::Generic(id) => {
                    if id == "category" || id == "budget" {
                        error_response(&state.config, &ApiError::internal(), &locale, None)
                    } else if let Some(template) = filter_schema_bodies::filter_schema_template(&id)
                    {
                        raw_json_response(
                            template.replace("@API_ROOT@", &api_root),
                            SUCCESS_CACHE_CONTROL,
                            true,
                        )
                    } else {
                        error_response(&state.config, &ApiError::not_found(), &locale, None)
                    }
                }
            }
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn query_filter_instance_schemas_get(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .filter_instance_schemas_view(&user, None)
        .await
    {
        Ok(view) => {
            let body = build_filter_schema_collection_body(
                &state.config.api_v3_root(),
                &view.filter_ids,
                view.project_id,
            );
            raw_json_response(body, SUCCESS_CACHE_CONTROL, true)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn workspace_query_filter_instance_schemas_get(
    State(state): State<AppState>,
    Path(workspace_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .filter_instance_schemas_view(&user, Some(&workspace_id))
        .await
    {
        Ok(view) => {
            let body = build_filter_schema_collection_body(
                &state.config.api_v3_root(),
                &view.filter_ids,
                view.project_id,
            );
            raw_json_response(body, SUCCESS_CACHE_CONTROL, true)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn query_schema_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.query_schema_view(&user, None).await {
        Ok(view) => {
            let body = render_query_schema_body(&view, &state.config.api_v3_root());
            raw_json_response(body, SUCCESS_CACHE_CONTROL, true)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn workspace_query_schema_get(
    State(state): State<AppState>,
    Path(workspace_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .query_schema_view(&user, Some(&workspace_id))
        .await
    {
        Ok(view) => {
            let body = render_query_schema_body(&view, &state.config.api_v3_root());
            raw_json_response(body, SUCCESS_CACHE_CONTROL, true)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn query_filter_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.query_filter_view(&user, &id).await {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let title = view.name.clone();
            let payload = QueryFilterHal {
                type_: "QueryFilter",
                id: view.id.clone(),
                links: QueryMetadataLinks {
                    self_link: HalLink {
                        href: format!("{api_root}/queries/filters/{}", view.id),
                        title: Some(title),
                        rel_type: None,
                        method: None,
                    },
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_query_results_params(
    api_root: &str,
    columns: &[String],
    filters_param: &str,
    highlighting_mode_param: Option<&str>,
    group_by: Option<&str>,
    highlighted: &[String],
    include_subprojects: bool,
    offset: &str,
    page_size: &str,
    query_id: Option<&str>,
    show_hierarchies: bool,
    show_sums: bool,
    sort_param: Option<&str>,
    timestamps_param: Option<&str>,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    for column in columns {
        parts.push(format!("columns%5B%5D={}", encode_query_component(column)));
    }
    parts.push(format!("filters={}", encode_query_component(filters_param)));
    if let Some(group_by) = group_by {
        parts.push(format!("groupBy={}", encode_query_component(group_by)));
    }
    for column in highlighted {
        let href = format!("{api_root}/queries/columns/{column}");
        parts.push(format!(
            "highlightedAttributes%5B%5D={}",
            encode_query_component(&href)
        ));
    }
    if let Some(mode) = highlighting_mode_param {
        parts.push(format!("highlightingMode={}", encode_query_component(mode)));
    }
    parts.push(format!(
        "includeSubprojects={}",
        if include_subprojects { "true" } else { "false" }
    ));
    parts.push(format!("offset={}", encode_query_component(offset)));
    parts.push(format!("pageSize={}", encode_query_component(page_size)));
    if let Some(query_id) = query_id {
        parts.push(format!("query_id={}", encode_query_component(query_id)));
    }
    parts.push(format!(
        "showHierarchies={}",
        if show_hierarchies { "true" } else { "false" }
    ));
    parts.push(format!(
        "showSums={}",
        if show_sums { "true" } else { "false" }
    ));
    if let Some(sort_param) = sort_param {
        parts.push(format!("sortBy={}", encode_query_component(sort_param)));
    }
    if let Some(timestamps) = timestamps_param {
        parts.push(format!("timestamps={}", encode_query_component(timestamps)));
    }
    parts.join("&")
}

fn collection_representations(repr_base: &str, params: &str) -> Vec<RepresentationLink> {
    let pdf_base = format!("{repr_base}.pdf?{params}");
    let xls_base = format!("{repr_base}.xls?{params}");
    let csv_base = format!("{repr_base}.csv?{params}");
    let atom_base = format!("{repr_base}.atom?{params}");
    vec![
        RepresentationLink {
            href: format!("{pdf_base}&pdf_export_type=table"),
            identifier: "pdf",
            rel_type: "application/pdf",
            title: "PDF Table",
        },
        RepresentationLink {
            href: format!("{pdf_base}&pdf_export_type=report&show_images=true"),
            identifier: "pdf-with-descriptions",
            rel_type: "application/pdf",
            title: "PDF Report with images",
        },
        RepresentationLink {
            href: format!("{pdf_base}&pdf_export_type=report"),
            identifier: "pdf-descr",
            rel_type: "application/pdf",
            title: "PDF Report",
        },
        RepresentationLink {
            href: xls_base.clone(),
            identifier: "xls",
            rel_type: "application/vnd.ms-excel",
            title: "XLS",
        },
        RepresentationLink {
            href: format!("{xls_base}&show_descriptions=true"),
            identifier: "xls-with-descriptions",
            rel_type: "application/vnd.ms-excel",
            title: "XLS with descriptions",
        },
        RepresentationLink {
            href: format!("{xls_base}&show_relations=true"),
            identifier: "xls-with-relations",
            rel_type: "application/vnd.ms-excel",
            title: "XLS with relations",
        },
        RepresentationLink {
            href: csv_base,
            identifier: "csv",
            rel_type: "text/csv",
            title: "CSV",
        },
        RepresentationLink {
            href: atom_base,
            identifier: "atom",
            rel_type: "application/atom+xml",
            title: "Atom",
        },
    ]
}

fn schema_link_and_collection(
    api_root: &str,
    schemas: &[WorkPackageSchemaView],
) -> (Option<HalLink>, Option<QuerySchemaCollectionHal>) {
    let schema_self_href = if schemas.is_empty() {
        None
    } else {
        let values = schemas
            .iter()
            .map(|schema| format!("\"{}-{}\"", schema.project_id, schema.type_id))
            .collect::<Vec<_>>()
            .join(", ");
        let raw_filter = format!("[{{id: {{operator: \"=\", values: [{values}]}}}}]");
        Some(format!(
            "{api_root}/work_packages/schemas?filters={}",
            encode_query_component(&raw_filter)
        ))
    };
    let schemas_link = schema_self_href.clone().map(HalLink::new);
    let schemas_embedded = schema_self_href.map(|href| {
        let elements: Vec<Box<serde_json::value::RawValue>> = schemas
            .iter()
            .map(|schema| {
                let body = work_package_schema_body(schema, api_root);
                serde_json::value::RawValue::from_string(body).unwrap_or_else(|_| {
                    serde_json::value::RawValue::from_string("{}".to_string())
                        .expect("static empty JSON object")
                })
            })
            .collect();
        let count = elements.len();
        QuerySchemaCollectionHal {
            type_: "Collection",
            total: count,
            count,
            embedded: QuerySchemaElementsHal { elements },
            links: QuerySchemaSelfLinksHal {
                self_link: HalLink::new(href),
            },
        }
    });
    (schemas_link, schemas_embedded)
}

#[allow(clippy::too_many_arguments)]
fn build_work_package_collection_params(
    api_root: &str,
    columns: Option<&[String]>,
    highlighted_attributes: Option<&[String]>,
    filters_json: &str,
    highlighting_mode_param: Option<&str>,
    group_by: Option<&str>,
    sort_json: Option<&str>,
    include_subprojects: bool,
    offset: &str,
    page_size: &str,
    show_hierarchies: bool,
    show_sums: bool,
    timestamps_param: Option<&str>,
) -> String {
    build_work_package_collection_params_with_select(
        api_root,
        columns,
        highlighted_attributes,
        filters_json,
        highlighting_mode_param,
        group_by,
        sort_json,
        include_subprojects,
        offset,
        page_size,
        None,
        show_hierarchies,
        show_sums,
        timestamps_param,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_work_package_collection_params_with_select(
    api_root: &str,
    columns: Option<&[String]>,
    highlighted_attributes: Option<&[String]>,
    filters_json: &str,
    highlighting_mode_param: Option<&str>,
    group_by: Option<&str>,
    sort_json: Option<&str>,
    include_subprojects: bool,
    offset: &str,
    page_size: &str,
    select_param: Option<&str>,
    show_hierarchies: bool,
    show_sums: bool,
    timestamps_param: Option<&str>,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(columns) = columns {
        for column in columns {
            parts.push(format!("columns%5B%5D={}", encode_query_component(column)));
        }
    }
    parts.push(format!("filters={}", encode_query_component(filters_json)));
    if let Some(group_by) = group_by {
        parts.push(format!("groupBy={}", encode_query_component(group_by)));
    }
    if let Some(highlighted_attributes) = highlighted_attributes {
        for attribute in highlighted_attributes {
            let href = format!("{api_root}/queries/columns/{attribute}");
            parts.push(format!(
                "highlightedAttributes%5B%5D={}",
                encode_query_component(&href)
            ));
        }
    }
    if let Some(mode) = highlighting_mode_param {
        parts.push(format!("highlightingMode={}", encode_query_component(mode)));
    }
    parts.push(format!(
        "includeSubprojects={}",
        if include_subprojects { "true" } else { "false" }
    ));
    parts.push(format!("offset={}", encode_query_component(offset)));
    parts.push(format!("pageSize={}", encode_query_component(page_size)));
    if let Some(select) = select_param {
        parts.push(format!("select={}", encode_query_component(select)));
    }
    parts.push(format!(
        "showHierarchies={}",
        if show_hierarchies { "true" } else { "false" }
    ));
    parts.push(format!(
        "showSums={}",
        if show_sums { "true" } else { "false" }
    ));
    if let Some(sort_json) = sort_json {
        parts.push(format!("sortBy={}", encode_query_component(sort_json)));
    }
    if let Some(timestamps) = timestamps_param {
        parts.push(format!("timestamps={}", encode_query_component(timestamps)));
    }
    parts.join("&")
}

fn query_default_hal(
    view: QueryDefaultView,
    api_root: &str,
    url_root: &str,
    self_props: &str,
) -> QueryDefaultHal {
    let QueryDefaultView {
        project,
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
        highlighting_mode_param: _,
        collection,
        can_create_query,
    } = view;
    let collection_hal = work_package_collection_hal(collection, api_root, url_root);
    let results_href = collection_hal.links.self_link.href.clone();
    let filter_hals: Vec<QueryFilterInstanceHal> = filters
        .into_iter()
        .map(|filter| {
            let values = filter
                .values
                .into_iter()
                .map(|value| QueryFilterValueLinkHal {
                    href: format!("{api_root}{}", value.path),
                    title: value.title,
                    templated: value.templated.then_some(true),
                })
                .collect();
            let filter_title = filter.name.clone();
            QueryFilterInstanceHal {
                type_: filter.type_name,
                name: filter.name,
                links: QueryFilterInstanceLinksHal {
                    schema: HalLink::new(format!(
                        "{api_root}/queries/filter_instance_schemas/{}",
                        filter.schema_id
                    )),
                    filter: HalLink {
                        href: format!("{api_root}/queries/filters/{}", filter.filter_id),
                        title: Some(filter_title),
                        rel_type: None,
                        method: None,
                    },
                    operator: HalLink {
                        href: format!(
                            "{api_root}/queries/operators/{}",
                            encode_query_component(&filter.operator)
                        ),
                        title: Some(filter.operator_title),
                        rel_type: None,
                        method: None,
                    },
                    values,
                },
            }
        })
        .collect();
    let mut sort_embed = Vec::new();
    let mut sort_links = Vec::new();
    for item in &sort_by {
        sort_embed.push(QuerySortByHal {
            type_: "QuerySortBy",
            id: item.id.clone(),
            name: item.name.clone(),
            displayable: item.displayable,
            links: QuerySortByLinks {
                self_link: HalLink {
                    href: format!("{api_root}/queries/sort_bys/{}", item.id),
                    title: Some(item.name.clone()),
                    rel_type: None,
                    method: None,
                },
                column: HalLink {
                    href: format!("{api_root}/queries/columns/{}", item.column_id),
                    title: Some(item.column_name.clone()),
                    rel_type: None,
                    method: None,
                },
                direction: HalLink {
                    href: format!(
                        "urn:openproject-org:api:v3:queries:directions:{}",
                        item.direction
                    ),
                    title: Some(item.direction_name.clone()),
                    rel_type: None,
                    method: None,
                },
            },
        });
        sort_links.push(HalLink {
            href: format!("{api_root}/queries/sort_bys/{}", item.id),
            title: Some(item.name.clone()),
            rel_type: None,
            method: None,
        });
    }
    let mut column_embed = Vec::new();
    let mut column_links = Vec::new();
    for column in &columns {
        let href = format!("{api_root}/queries/columns/{}", column.id);
        let title = Some(column.name.clone());
        column_embed.push(QueryMetadataHal {
            type_: "QueryColumn::Property",
            id: column.id.clone(),
            name: column.name.clone(),
            links: QueryMetadataLinks {
                self_link: HalLink {
                    href: href.clone(),
                    title: title.clone(),
                    rel_type: None,
                    method: None,
                },
            },
        });
        column_links.push(HalLink {
            href,
            title,
            rel_type: None,
            method: None,
        });
    }
    let mut highlighted_embed = Vec::new();
    let mut highlighted_links = Vec::new();
    for column in &highlighted_columns {
        let href = format!("{api_root}/queries/columns/{}", column.id);
        let title = Some(column.name.clone());
        highlighted_embed.push(QueryMetadataHal {
            type_: "QueryColumn::Property",
            id: column.id.clone(),
            name: column.name.clone(),
            links: QueryMetadataLinks {
                self_link: HalLink {
                    href: href.clone(),
                    title: title.clone(),
                    rel_type: None,
                    method: None,
                },
            },
        });
        highlighted_links.push(HalLink {
            href,
            title,
            rel_type: None,
            method: None,
        });
    }
    let user_name = user.name.clone();
    let user_id = user.id;
    let self_base = match project_id {
        Some(project_id) => format!("{api_root}/workspaces/{project_id}/queries/default"),
        None => format!("{api_root}/queries/default"),
    };
    let self_href = if self_props.is_empty() {
        self_base
    } else {
        format!("{self_base}?{self_props}")
    };
    let links = QueryDefaultLinksHal {
        self_link: HalLink::new(self_href),
        project: QueryProjectLinkHal {
            href: project_id.map(|project_id| format!("{api_root}/projects/{project_id}")),
            title: project_title,
        },
        results: HalLink::new(results_href),
        schema: HalLink::new(match (project_id, project_identifier.as_deref()) {
            (Some(_), Some(identifier)) => {
                format!("{api_root}/workspaces/{identifier}/queries/schema")
            }
            _ => format!("{api_root}/queries/schema"),
        }),
        update: MethodLinkHal {
            href: format!("{api_root}/queries/form"),
            method: "post",
        },
        update_immediately: can_create_query.then(|| MethodLinkHal {
            href: format!("{api_root}/queries"),
            method: "patch",
        }),
        update_ordered_work_packages: can_create_query.then(|| MethodLinkHal {
            href: format!("{api_root}/queries/order"),
            method: "put",
        }),
        user: HalLink {
            href: format!("{api_root}/users/{user_id}"),
            title: Some(user_name),
            rel_type: None,
            method: None,
        },
        sort_by: sort_links,
        group_by: QueryGroupByLinkHal {
            href: group_by
                .as_ref()
                .map(|item| format!("{api_root}/queries/group_bys/{}", item.id)),
            title: group_by.as_ref().map(|item| item.name.clone()),
        },
        columns: column_links,
        highlighted_attributes: highlighted_links,
    };
    QueryDefaultHal {
        type_: "Query",
        starred: false,
        created_at: None,
        updated_at: None,
        filters: filter_hals,
        include_subprojects,
        sums,
        public: false,
        hidden: true,
        timeline_visible,
        show_hierarchies,
        timeline_zoom_level,
        timeline_labels: raw_json_value(&timeline_labels_json),
        timestamps,
        display_representation,
        highlighting_mode,
        embedded: QueryDefaultEmbeddedHal {
            project: project.map(|project| project_hal_inner(project, api_root, false)),
            user: user_hal(user, api_root),
            sort_by: sort_embed,
            group_by: group_by.as_ref().map(|item| QueryMetadataHal {
                type_: "QueryGroupBy",
                id: item.id.clone(),
                name: item.name.clone(),
                links: QueryMetadataLinks {
                    self_link: HalLink {
                        href: format!("{api_root}/queries/group_bys/{}", item.id),
                        title: Some(item.name.clone()),
                        rel_type: None,
                        method: None,
                    },
                },
            }),
            columns: column_embed,
            highlighted_attributes: highlighted_embed,
            results: collection_hal,
        },
        links,
    }
}

#[allow(clippy::too_many_arguments)]
fn actions_collection_select_response(
    elements: &[ActionView],
    total: i64,
    page: i64,
    page_size: i64,
    filters_json: &str,
    raw_query: Option<&str>,
    base_path: &str,
    config: &WebConfig,
    locale: &str,
) -> Option<Response> {
    let raw_select = match work_package_select::extract_sql_index_select_param(raw_query) {
        Ok(Some(value)) => value,
        Ok(None) => return None,
        Err(error) => return Some(error_response(config, &error, locale, None)),
    };
    match work_package_select::actions_collection_select_json(
        elements,
        total,
        page,
        page_size,
        filters_json,
        &raw_select,
        base_path,
        &config.api_v3_root(),
    ) {
        Ok(body) => Some(raw_json_response(body, SUCCESS_CACHE_CONTROL, true)),
        Err(error) => Some(error_response(config, &error, locale, None)),
    }
}

#[allow(clippy::too_many_arguments)]
fn user_collection_select_response(
    elements: &[UserView],
    total: i64,
    page: i64,
    page_size: i64,
    filters_json: &str,
    sort_json: Option<&str>,
    raw_query: Option<&str>,
    base_path: &str,
    principal_mode: bool,
    config: &WebConfig,
    locale: &str,
) -> Option<Response> {
    let raw_select = match work_package_select::extract_sql_index_select_param(raw_query) {
        Ok(Some(value)) => value,
        Ok(None) => return None,
        Err(error) => return Some(error_response(config, &error, locale, None)),
    };
    match work_package_select::user_collection_select_json(
        elements,
        total,
        page,
        page_size,
        filters_json,
        sort_json,
        &raw_select,
        base_path,
        &config.api_v3_root(),
        principal_mode,
    ) {
        Ok(body) => Some(raw_json_response(body, SUCCESS_CACHE_CONTROL, true)),
        Err(error) => Some(error_response(config, &error, locale, None)),
    }
}

#[allow(clippy::too_many_arguments)]
fn named_principal_collection_select_response(
    elements: &[(i64, String)],
    element_type: &str,
    link_segment: &str,
    total: i64,
    page: i64,
    page_size: i64,
    filters_json: &str,
    sort_json: Option<&str>,
    raw_query: Option<&str>,
    base_path: &str,
    config: &WebConfig,
    locale: &str,
) -> Option<Response> {
    let raw_select = match work_package_select::extract_sql_index_select_param(raw_query) {
        Ok(Some(value)) => value,
        Ok(None) => return None,
        Err(error) => return Some(error_response(config, &error, locale, None)),
    };
    match work_package_select::named_principal_collection_select_json(
        elements,
        element_type,
        link_segment,
        total,
        page,
        page_size,
        filters_json,
        sort_json,
        &raw_select,
        base_path,
        &config.api_v3_root(),
    ) {
        Ok(body) => Some(raw_json_response(body, SUCCESS_CACHE_CONTROL, true)),
        Err(error) => Some(error_response(config, &error, locale, None)),
    }
}

#[allow(clippy::too_many_arguments)]
fn notification_collection_select_response(
    page: i64,
    page_size: i64,
    filters_json: &str,
    sort_json: Option<&str>,
    raw_query: Option<&str>,
    base_path: &str,
    config: &WebConfig,
    locale: &str,
) -> Option<Response> {
    let raw_select = match work_package_select::extract_sql_index_select_param(raw_query) {
        Ok(Some(value)) => value,
        Ok(None) => return None,
        Err(error) => return Some(error_response(config, &error, locale, None)),
    };
    match work_package_select::notification_collection_select_json(
        page,
        page_size,
        filters_json,
        sort_json,
        &raw_select,
        base_path,
    ) {
        Ok(body) => Some(raw_json_response(body, SUCCESS_CACHE_CONTROL, true)),
        Err(error) => Some(error_response(config, &error, locale, None)),
    }
}

fn project_collection_select_response(
    view: &ProjectListView,
    raw_query: Option<&str>,
    base_path: &str,
    element_type: &str,
    config: &WebConfig,
    locale: &str,
) -> Option<Response> {
    let raw_select = match work_package_select::extract_sql_index_select_param(raw_query) {
        Ok(Some(value)) => value,
        Ok(None) => return None,
        Err(error) => return Some(error_response(config, &error, locale, None)),
    };
    match work_package_select::project_collection_select_json(
        view,
        &raw_select,
        base_path,
        element_type,
        &config.api_v3_root(),
    ) {
        Ok(body) => Some(raw_json_response(body, SUCCESS_CACHE_CONTROL, true)),
        Err(error) => Some(error_response(config, &error, locale, None)),
    }
}

fn work_package_collection_response(
    view: WorkPackageCollectionView,
    raw_query: Option<&str>,
    config: &WebConfig,
    locale: &str,
) -> Response {
    let select_param = match work_package_select::extract_select_param(raw_query) {
        Ok(value) => value,
        Err(error) => return error_response(config, &error, locale, None),
    };
    if let Some(raw_select) = select_param {
        match work_package_select::work_package_collection_select_json(
            &view,
            &raw_select,
            &config.api_v3_root(),
        ) {
            Ok(body) => raw_json_response(body, SUCCESS_CACHE_CONTROL, true),
            Err(error) => error_response(config, &error, locale, None),
        }
    } else {
        let payload = work_package_collection_hal(view, &config.api_v3_root(), &config.url_root);
        json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
    }
}

fn work_package_collection_hal(
    view: WorkPackageCollectionView,
    api_root: &str,
    url_root: &str,
) -> WorkPackageCollectionHal {
    let WorkPackageCollectionView {
        total,
        page,
        page_size,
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
    } = view;
    let base = match project_id {
        Some(project_id) => format!("{api_root}/workspaces/{project_id}/work_packages"),
        None => format!("{api_root}/work_packages"),
    };
    let page_str = page.to_string();
    let page_size_str = page_size.to_string();
    let links_highlighted = if highlighting_mode_param
        .as_deref()
        .is_none_or(|mode| mode == "inline")
    {
        highlighted_attributes_param.as_deref()
    } else {
        None
    };
    let self_params = build_work_package_collection_params(
        api_root,
        columns_param.as_deref(),
        links_highlighted,
        &filters_param,
        highlighting_mode_param.as_deref(),
        group_by_param.as_deref(),
        sort_param.as_deref(),
        include_subprojects,
        &page_str,
        &page_size_str,
        show_hierarchies,
        show_sums,
        timestamps_param.as_deref(),
    );
    let jump_params = build_work_package_collection_params(
        api_root,
        columns_param.as_deref(),
        links_highlighted,
        &filters_param,
        highlighting_mode_param.as_deref(),
        group_by_param.as_deref(),
        sort_param.as_deref(),
        include_subprojects,
        "{offset}",
        &page_size_str,
        show_hierarchies,
        show_sums,
        timestamps_param.as_deref(),
    );
    let size_params = build_work_package_collection_params(
        api_root,
        columns_param.as_deref(),
        links_highlighted,
        &filters_param,
        highlighting_mode_param.as_deref(),
        group_by_param.as_deref(),
        sort_param.as_deref(),
        include_subprojects,
        &page_str,
        "{size}",
        show_hierarchies,
        show_sums,
        timestamps_param.as_deref(),
    );
    let previous_by_offset = (page > 1).then(|| {
        let prev = (page - 1).to_string();
        HalLink::new(format!(
            "{base}?{}",
            build_work_package_collection_params(
                api_root,
                columns_param.as_deref(),
                links_highlighted,
                &filters_param,
                highlighting_mode_param.as_deref(),
                group_by_param.as_deref(),
                sort_param.as_deref(),
                include_subprojects,
                &prev,
                &page_size_str,
                show_hierarchies,
                show_sums,
                timestamps_param.as_deref(),
            )
        ))
    });
    let next_by_offset = ((page as i128 * page_size as i128) < total as i128).then(|| {
        let next = (page + 1).to_string();
        HalLink::new(format!(
            "{base}?{}",
            build_work_package_collection_params(
                api_root,
                columns_param.as_deref(),
                links_highlighted,
                &filters_param,
                highlighting_mode_param.as_deref(),
                group_by_param.as_deref(),
                sort_param.as_deref(),
                include_subprojects,
                &next,
                &page_size_str,
                show_hierarchies,
                show_sums,
                timestamps_param.as_deref(),
            )
        ))
    });
    let (schemas_link, schemas_embedded) = schema_link_and_collection(api_root, &schemas);
    let element_hals: Vec<WorkPackageHal> = elements
        .into_iter()
        .map(|element| work_package_hal(element, api_root, false))
        .collect();
    let count = element_hals.len();
    let representations = can_export_work_packages.then(|| {
        let repr_base = match project_identifier.as_deref() {
            Some(identifier) => format!("{url_root}/projects/{identifier}/work_packages"),
            None => format!("{url_root}/work_packages"),
        };
        collection_representations(&repr_base, &self_params)
    });
    let group_hals: Option<Vec<WorkPackageGroupHal>> = group_by_param.as_ref().map(|_| {
        groups
            .into_iter()
            .map(|group| WorkPackageGroupHal {
                value: group.value,
                count: group.count,
                sums: group.sums.map(work_package_sums_hal),
                links: WorkPackageGroupLinksHal {
                    value_link: group
                        .links
                        .into_iter()
                        .map(|link| WorkPackageGroupValueLinkHal {
                            href: link.path.map(|path| format!("{api_root}{path}")),
                            title: link.title,
                        })
                        .collect(),
                    group_by: HalLink {
                        href: format!("{api_root}/queries/group_bys/{}", group.group_by_link),
                        title: Some(group.group_by_title),
                        rel_type: None,
                        method: None,
                    },
                },
            })
            .collect()
    });
    let links = WorkPackageCollectionLinksHal {
        self_link: HalLink::new(format!("{base}?{self_params}")),
        jump_to: TemplatedLink {
            href: format!("{base}?{jump_params}"),
            templated: true,
        },
        change_size: TemplatedLink {
            href: format!("{base}?{size_params}"),
            templated: true,
        },
        previous_by_offset,
        next_by_offset,
        sums_schema: show_sums
            .then(|| HalLink::new(format!("{api_root}/work_packages/schemas/sums"))),
        edit_work_package: can_edit_work_packages.then(|| MethodTemplatedLinkHal {
            href: format!("{api_root}/work_packages/{{work_package_id}}/form"),
            method: "post",
            templated: true,
        }),
        create_work_package: can_add_work_packages.then(|| MethodLinkHal {
            href: format!("{api_root}/work_packages/form"),
            method: "post",
        }),
        create_work_package_immediate: can_add_work_packages.then(|| MethodLinkHal {
            href: format!("{api_root}/work_packages"),
            method: "post",
        }),
        schemas: schemas_link,
        representations,
    };
    WorkPackageCollectionHal {
        type_: "WorkPackageCollection",
        total,
        count,
        groups: group_hals,
        page_size,
        offset: page,
        total_sums: total_sums.map(work_package_sums_hal),
        embedded: QueryResultsEmbeddedHal {
            elements: element_hals,
            schemas: schemas_embedded,
        },
        links,
    }
}

fn query_detail_hal(
    view: QueryDetailView,
    api_root: &str,
    url_root: &str,
    embed_embedded: bool,
    self_props: &str,
) -> QueryDetailHal {
    let QueryDetailView {
        id,
        name,
        starred,
        created_at,
        updated_at,
        filters,
        include_subprojects,
        sums,
        public,
        hidden,
        timeline_visible,
        show_hierarchies,
        timeline_zoom_level,
        timeline_labels_json,
        timestamps,
        display_representation,
        highlighting_mode,
        highlighting_mode_param,
        user,
        sort_by,
        group_by,
        group_by_param,
        columns,
        highlighted_columns,
        filters_param,
        sort_param,
        project_id,
        project_title,
        project_identifier,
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
        omit_results_highlighted,
    } = view;
    let column_ids: Vec<String> = columns.iter().map(|column| column.id.clone()).collect();
    let highlighted_ids: Vec<String> = highlighted_columns
        .iter()
        .map(|column| column.id.clone())
        .collect();
    let results_columns: &[String] = if include_columns_in_results {
        &column_ids
    } else {
        &[]
    };
    let results_highlighted: &[String] = if include_highlighted_in_results
        && highlighting_mode == "inline"
        && !omit_results_highlighted
    {
        &highlighted_ids
    } else {
        &[]
    };
    let results_page_size_str = results_page_size.to_string();
    let results_offset_str = results_offset.to_string();
    let results_query_id_str = results_query_id.map(|id| id.to_string());
    let timestamps_param =
        if timestamps.is_empty() || (timestamps.len() == 1 && timestamps[0] == "PT0S") {
            None
        } else {
            Some(timestamps.join(","))
        };
    let link_results_offset =
        query_props_value(self_props, "offset").unwrap_or_else(|| "1".to_string());
    let link_results_page_size =
        query_props_value(self_props, "pageSize").unwrap_or_else(|| "20".to_string());
    let base_params = build_query_results_params(
        api_root,
        results_columns,
        &filters_param,
        highlighting_mode_param.as_deref(),
        group_by_param.as_deref(),
        results_highlighted,
        include_subprojects,
        &link_results_offset,
        &link_results_page_size,
        None,
        show_hierarchies,
        sums,
        sort_param.as_deref(),
        timestamps_param.as_deref(),
    );
    let results_self_params = build_query_results_params(
        api_root,
        results_columns,
        &filters_param,
        highlighting_mode_param.as_deref(),
        group_by_param.as_deref(),
        results_highlighted,
        include_subprojects,
        &results_offset_str,
        &results_page_size_str,
        results_query_id_str.as_deref(),
        show_hierarchies,
        sums,
        sort_param.as_deref(),
        timestamps_param.as_deref(),
    );
    let jump_params = build_query_results_params(
        api_root,
        results_columns,
        &filters_param,
        highlighting_mode_param.as_deref(),
        group_by_param.as_deref(),
        results_highlighted,
        include_subprojects,
        "{offset}",
        &results_page_size_str,
        results_query_id_str.as_deref(),
        show_hierarchies,
        sums,
        sort_param.as_deref(),
        timestamps_param.as_deref(),
    );
    let size_params = build_query_results_params(
        api_root,
        results_columns,
        &filters_param,
        highlighting_mode_param.as_deref(),
        group_by_param.as_deref(),
        results_highlighted,
        include_subprojects,
        &results_offset_str,
        "{size}",
        results_query_id_str.as_deref(),
        show_hierarchies,
        sums,
        sort_param.as_deref(),
        timestamps_param.as_deref(),
    );
    let results_base = match project_id {
        Some(project_id) => format!("{api_root}/workspaces/{project_id}/work_packages"),
        None => format!("{api_root}/work_packages"),
    };
    let self_href = format!("{results_base}?{base_params}");
    let results_self_href = format!("{results_base}?{results_self_params}");
    let jump_href = format!("{results_base}?{jump_params}");
    let size_href = format!("{results_base}?{size_params}");
    let previous_by_offset = (results_offset > 1).then(|| {
        let prev = (results_offset - 1).to_string();
        HalLink::new(format!(
            "{results_base}?{}",
            build_query_results_params(
                api_root,
                results_columns,
                &filters_param,
                highlighting_mode_param.as_deref(),
                group_by_param.as_deref(),
                results_highlighted,
                include_subprojects,
                &prev,
                &results_page_size_str,
                results_query_id_str.as_deref(),
                show_hierarchies,
                sums,
                sort_param.as_deref(),
                timestamps_param.as_deref(),
            )
        ))
    });
    let next_by_offset =
        ((results_offset as i128 * results_page_size as i128) < result_total as i128).then(|| {
            let next = (results_offset + 1).to_string();
            HalLink::new(format!(
                "{results_base}?{}",
                build_query_results_params(
                    api_root,
                    results_columns,
                    &filters_param,
                    highlighting_mode_param.as_deref(),
                    group_by_param.as_deref(),
                    results_highlighted,
                    include_subprojects,
                    &next,
                    &results_page_size_str,
                    results_query_id_str.as_deref(),
                    show_hierarchies,
                    sums,
                    sort_param.as_deref(),
                    timestamps_param.as_deref(),
                )
            ))
        });
    let has_total_sums = results_total_sums.is_some();
    let total_sums_hal = results_total_sums.map(work_package_sums_hal);
    let repr_base = match project_identifier.as_deref() {
        Some(identifier) => format!("{url_root}/projects/{identifier}/work_packages"),
        None => format!("{url_root}/work_packages"),
    };
    let representations = collection_representations(&repr_base, &results_self_params);
    let (schemas_link, schemas_embedded) = schema_link_and_collection(api_root, &result_schemas);
    let elements: Vec<WorkPackageHal> = result_elements
        .into_iter()
        .map(|element| work_package_hal(element, api_root, false))
        .collect();
    let count = elements.len();
    let groups = if group_by.is_none() {
        None
    } else {
        let group_href = group_by
            .as_ref()
            .map(|item| format!("{api_root}/queries/group_bys/{}", item.id))
            .unwrap_or_default();
        let group_title = group_by
            .as_ref()
            .map(|item| item.name.clone())
            .unwrap_or_default();
        Some(
            result_groups
                .into_iter()
                .map(|group| QueryGroupHal {
                    value: group.value,
                    count: group.count,
                    sums: group.sums.map(work_package_sums_hal),
                    links: QueryGroupLinksHal {
                        value_link: group
                            .links
                            .into_iter()
                            .map(|link| WorkPackageGroupValueLinkHal {
                                href: link.path.map(|path| format!("{api_root}{path}")),
                                title: link.title,
                            })
                            .collect(),
                        group_by: QueryGroupByTitleHal {
                            href: group_href.clone(),
                            title: group_title.clone(),
                        },
                    },
                })
                .collect(),
        )
    };
    let results = QueryResultsHal {
        type_: "WorkPackageCollection",
        total: result_total,
        count,
        groups,
        page_size: results_page_size,
        offset: results_offset,
        total_sums: total_sums_hal,
        embedded: QueryResultsEmbeddedHal {
            elements,
            schemas: schemas_embedded,
        },
        links: QueryResultsLinksHal {
            self_link: HalLink::new(results_self_href),
            jump_to: TemplatedLink {
                href: jump_href,
                templated: true,
            },
            change_size: TemplatedLink {
                href: size_href,
                templated: true,
            },
            previous_by_offset,
            next_by_offset,
            sums_schema: has_total_sums
                .then(|| HalLink::new(format!("{api_root}/work_packages/schemas/sums"))),
            edit_work_package: MethodTemplatedLinkHal {
                href: format!("{api_root}/work_packages/{{work_package_id}}/form"),
                method: "post",
                templated: true,
            },
            create_work_package: MethodLinkHal {
                href: format!("{api_root}/work_packages/form"),
                method: "post",
            },
            create_work_package_immediate: MethodLinkHal {
                href: format!("{api_root}/work_packages"),
                method: "post",
            },
            schemas: schemas_link,
            representations,
        },
    };
    let filter_hals: Vec<QueryFilterInstanceHal> = filters
        .into_iter()
        .map(|filter| {
            let values = filter
                .values
                .into_iter()
                .map(|value| QueryFilterValueLinkHal {
                    href: format!("{api_root}{}", value.path),
                    title: value.title,
                    templated: value.templated.then_some(true),
                })
                .collect();
            let filter_title = filter.name.clone();
            QueryFilterInstanceHal {
                type_: filter.type_name,
                name: filter.name,
                links: QueryFilterInstanceLinksHal {
                    schema: HalLink::new(format!(
                        "{api_root}/queries/filter_instance_schemas/{}",
                        filter.schema_id
                    )),
                    filter: HalLink {
                        href: format!("{api_root}/queries/filters/{}", filter.filter_id),
                        title: Some(filter_title),
                        rel_type: None,
                        method: None,
                    },
                    operator: HalLink {
                        href: format!(
                            "{api_root}/queries/operators/{}",
                            encode_query_component(&filter.operator)
                        ),
                        title: Some(filter.operator_title),
                        rel_type: None,
                        method: None,
                    },
                    values,
                },
            }
        })
        .collect();
    let mut sort_embed = Vec::new();
    let mut sort_links = Vec::new();
    for item in &sort_by {
        sort_embed.push(QuerySortByHal {
            type_: "QuerySortBy",
            id: item.id.clone(),
            name: item.name.clone(),
            displayable: item.displayable,
            links: QuerySortByLinks {
                self_link: HalLink {
                    href: format!("{api_root}/queries/sort_bys/{}", item.id),
                    title: Some(item.name.clone()),
                    rel_type: None,
                    method: None,
                },
                column: HalLink {
                    href: format!("{api_root}/queries/columns/{}", item.column_id),
                    title: Some(item.column_name.clone()),
                    rel_type: None,
                    method: None,
                },
                direction: HalLink {
                    href: format!(
                        "urn:openproject-org:api:v3:queries:directions:{}",
                        item.direction
                    ),
                    title: Some(item.direction_name.clone()),
                    rel_type: None,
                    method: None,
                },
            },
        });
        sort_links.push(HalLink {
            href: format!("{api_root}/queries/sort_bys/{}", item.id),
            title: Some(item.name.clone()),
            rel_type: None,
            method: None,
        });
    }
    let mut column_embed = Vec::new();
    let mut column_links = Vec::new();
    for column in columns {
        let href = format!("{api_root}/queries/columns/{}", column.id);
        let title = Some(column.name.clone());
        column_embed.push(QueryMetadataHal {
            type_: "QueryColumn::Property",
            id: column.id.clone(),
            name: column.name.clone(),
            links: QueryMetadataLinks {
                self_link: HalLink {
                    href: href.clone(),
                    title: title.clone(),
                    rel_type: None,
                    method: None,
                },
            },
        });
        column_links.push(HalLink {
            href,
            title,
            rel_type: None,
            method: None,
        });
    }
    let mut highlighted_embed = Vec::new();
    let mut highlighted_links = Vec::new();
    for column in highlighted_columns {
        let href = format!("{api_root}/queries/columns/{}", column.id);
        let title = Some(column.name.clone());
        highlighted_embed.push(QueryMetadataHal {
            type_: "QueryColumn::Property",
            id: column.id.clone(),
            name: column.name.clone(),
            links: QueryMetadataLinks {
                self_link: HalLink {
                    href: href.clone(),
                    title: title.clone(),
                    rel_type: None,
                    method: None,
                },
            },
        });
        highlighted_links.push(HalLink {
            href,
            title,
            rel_type: None,
            method: None,
        });
    }
    let user_name = user.name.clone();
    let user_id = user.id;
    let query_href = format!("{api_root}/queries/{id}");
    let query_self_href = if self_props.is_empty() {
        query_href.clone()
    } else {
        format!("{query_href}?{self_props}")
    };
    let links = QueryDetailLinksHal {
        self_link: HalLink {
            href: query_self_href,
            title: Some(name.clone()),
            rel_type: None,
            method: None,
        },
        project: QueryProjectLinkHal {
            href: project_id.map(|project_id| format!("{api_root}/projects/{project_id}")),
            title: project_title.clone(),
        },
        results: HalLink::new(self_href),
        star: (!starred).then(|| MethodLinkHal {
            href: format!("{api_root}/queries/{id}/star"),
            method: "patch",
        }),
        unstar: starred.then(|| MethodLinkHal {
            href: format!("{api_root}/queries/{id}/unstar"),
            method: "patch",
        }),
        schema: HalLink::new(match (project_id, project_identifier.as_deref()) {
            (Some(_), Some(identifier)) => {
                format!("{api_root}/workspaces/{identifier}/queries/schema")
            }
            _ => format!("{api_root}/queries/schema"),
        }),
        update: MethodLinkHal {
            href: format!("{api_root}/queries/{id}/form"),
            method: "post",
        },
        update_immediately: MethodLinkHal {
            href: query_href.clone(),
            method: "patch",
        },
        update_ordered_work_packages: MethodLinkHal {
            href: format!("{api_root}/queries/{id}/order"),
            method: "put",
        },
        delete: MethodLinkHal {
            href: query_href,
            method: "delete",
        },
        ical_url: None,
        user: HalLink {
            href: format!("{api_root}/users/{user_id}"),
            title: Some(user_name),
            rel_type: None,
            method: None,
        },
        sort_by: sort_links,
        group_by: QueryGroupByLinkHal {
            href: group_by
                .as_ref()
                .map(|item| format!("{api_root}/queries/group_bys/{}", item.id)),
            title: group_by.as_ref().map(|item| item.name.clone()),
        },
        columns: column_links,
        highlighted_attributes: highlighted_links,
    };
    let group_by_embed = group_by.as_ref().map(|item| QueryMetadataHal {
        type_: "QueryGroupBy",
        id: item.id.clone(),
        name: item.name.clone(),
        links: QueryMetadataLinks {
            self_link: HalLink {
                href: format!("{api_root}/queries/group_bys/{}", item.id),
                title: Some(item.name.clone()),
                rel_type: None,
                method: None,
            },
        },
    });
    let timeline_labels = raw_json_value(&timeline_labels_json);
    QueryDetailHal {
        type_: "Query",
        starred,
        id,
        name,
        created_at,
        updated_at,
        filters: filter_hals,
        include_subprojects,
        sums,
        public,
        hidden,
        timeline_visible,
        show_hierarchies,
        timeline_zoom_level,
        timeline_labels,
        timestamps,
        display_representation,
        highlighting_mode,
        embedded: if embed_embedded {
            Some(QueryDetailEmbeddedHal {
                project: project.map(|project| project_hal_inner(project, api_root, false)),
                user: user_hal(user, api_root),
                sort_by: sort_embed,
                group_by: group_by_embed,
                columns: column_embed,
                highlighted_attributes: highlighted_embed,
                results,
            })
        } else {
            None
        },
        links,
    }
}

async fn query_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<QueryDetailQueryRaw>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    let (columns, highlighted) = match parse_collection_column_params(raw_query.as_deref()) {
        CollectionColumnParams::Parsed {
            columns,
            highlighted,
        } => (columns, highlighted),
        CollectionColumnParams::PlainColumns => {
            return error_response(&state.config, &ApiError::internal(), &locale, None);
        }
        CollectionColumnParams::BadQuery => {
            return collection_query_bad_request_response();
        }
    };
    let self_props = query_detail_self_props(raw_query.as_deref());
    let params = query.into_params(columns, highlighted);
    match state
        .service
        .query_detail_view(&user, parsed_id, params)
        .await
    {
        Ok(view) => {
            let payload = query_detail_hal(
                view,
                &state.config.api_v3_root(),
                &state.config.url_root,
                true,
                &self_props,
            );
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn query_column_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.query_column_view(&user, &id).await {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            match view {
                QueryColumnView::Property(item) => {
                    let title = item.name.clone();
                    let href = format!("{api_root}/queries/columns/{}", item.id);
                    let payload = QueryMetadataHal {
                        type_: "QueryColumn::Property",
                        id: item.id,
                        name: item.name,
                        links: QueryMetadataLinks {
                            self_link: HalLink {
                                href,
                                title: Some(title),
                                rel_type: None,
                                method: None,
                            },
                        },
                    };
                    json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
                }
                QueryColumnView::RelationChild(item) => {
                    let title = item.name.clone();
                    let href = format!("{api_root}/queries/columns/{}", item.id);
                    let payload = QueryMetadataHal {
                        type_: "QueryColumn::RelationChild",
                        id: item.id,
                        name: item.name,
                        links: QueryMetadataLinks {
                            self_link: HalLink {
                                href,
                                title: Some(title),
                                rel_type: None,
                                method: None,
                            },
                        },
                    };
                    json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
                }
                QueryColumnView::RelationOfType {
                    item,
                    relation_type,
                } => {
                    let title = item.name.clone();
                    let href = format!("{api_root}/queries/columns/{}", item.id);
                    let payload = QueryRelationOfTypeColumnHal {
                        type_: "QueryColumn::RelationOfType",
                        id: item.id,
                        name: item.name,
                        relation_type,
                        links: QueryMetadataLinks {
                            self_link: HalLink {
                                href,
                                title: Some(title),
                                rel_type: None,
                                method: None,
                            },
                        },
                    };
                    json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
                }
                QueryColumnView::RelationToType {
                    item,
                    type_id,
                    type_name,
                } => {
                    let title = item.name.clone();
                    let href = format!("{api_root}/queries/columns/{}", item.id);
                    let payload = QueryRelationToTypeColumnHal {
                        type_: "QueryColumn::RelationToType",
                        id: item.id,
                        name: item.name,
                        links: QueryRelationToTypeColumnLinks {
                            self_link: HalLink {
                                href,
                                title: Some(title),
                                rel_type: None,
                                method: None,
                            },
                            type_link: HalLink {
                                href: format!("{api_root}/types/{type_id}"),
                                title: Some(type_name),
                                rel_type: None,
                                method: None,
                            },
                        },
                    };
                    json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
                }
            }
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn query_group_by_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.query_group_by_view(&user, &id).await {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let title = view.name.clone();
            let payload = QueryMetadataHal {
                type_: "QueryGroupBy",
                id: view.id.clone(),
                name: view.name,
                links: QueryMetadataLinks {
                    self_link: HalLink {
                        href: format!("{api_root}/queries/group_bys/{}", view.id),
                        title: Some(title),
                        rel_type: None,
                        method: None,
                    },
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn query_operator_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.query_operator_view(&user, &id).await {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let title = view.name.clone();
            let payload = QueryMetadataHal {
                type_: "QueryOperator",
                id: view.id.clone(),
                name: view.name,
                links: QueryMetadataLinks {
                    self_link: HalLink {
                        href: format!(
                            "{api_root}/queries/operators/{}",
                            encode_query_component(&view.id)
                        ),
                        title: Some(title),
                        rel_type: None,
                        method: None,
                    },
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn query_sort_by_get(
    State(state): State<AppState>,
    Path(spec): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.query_sort_by_view(&user, &spec).await {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let title = view.name.clone();
            let payload = QuerySortByHal {
                type_: "QuerySortBy",
                id: view.id.clone(),
                name: view.name,
                displayable: view.displayable,
                links: QuerySortByLinks {
                    self_link: HalLink {
                        href: format!("{api_root}/queries/sort_bys/{}", view.id),
                        title: Some(title),
                        rel_type: None,
                        method: None,
                    },
                    column: HalLink {
                        href: format!("{api_root}/queries/columns/{}", view.column_id),
                        title: Some(view.column_name),
                        rel_type: None,
                        method: None,
                    },
                    direction: HalLink {
                        href: format!(
                            "urn:openproject-org:api:v3:queries:directions:{}",
                            view.direction
                        ),
                        title: Some(view.direction_name),
                        rel_type: None,
                        method: None,
                    },
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn share_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state.service.share_detail_view(&user, parsed_id).await {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let project_id = view.project.id;
            let project_title = view.project_title.clone();
            let entity_id = view.entity.record.id;
            let entity_subject = view.entity.record.subject.clone();
            let entity_title = view.entity_title.clone().or(Some(entity_subject));
            let principal_id = view.principal.id;
            let principal_name = view.principal.name.clone();
            let role_links: Vec<HalLink> = view
                .roles
                .iter()
                .map(|role| HalLink {
                    href: format!("{api_root}/roles/{}", role.id),
                    title: Some(role.name.clone()),
                    rel_type: None,
                    method: None,
                })
                .collect();
            let links = ShareLinks {
                self_link: HalLink {
                    href: format!("{api_root}/shares/{}", view.id),
                    title: Some(principal_name.clone()),
                    rel_type: None,
                    method: None,
                },
                project: HalLink {
                    href: format!("{api_root}/projects/{project_id}"),
                    title: Some(project_title.clone()),
                    rel_type: None,
                    method: None,
                },
                entity: HalLink {
                    href: format!("{api_root}/work_packages/{entity_id}"),
                    title: entity_title.clone(),
                    rel_type: None,
                    method: None,
                },
                principal: HalLink {
                    href: format!("{api_root}/users/{principal_id}"),
                    title: Some(principal_name.clone()),
                    rel_type: None,
                    method: None,
                },
                roles: role_links,
            };
            let roles: Vec<RoleHal> = view
                .roles
                .into_iter()
                .map(|role| role_hal(role, &api_root))
                .collect();
            let payload = ShareDetailHal {
                type_: "Share",
                id: view.id,
                created_at: view.created_at,
                updated_at: view.updated_at,
                embedded: ShareDetailEmbeddedHal {
                    project: project_hal_inner(view.project, &api_root, false),
                    entity: work_package_hal(view.entity, &api_root, false),
                    principal: user_hal(view.principal, &api_root),
                    roles,
                },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn shares_list_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .shares_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let elements: Vec<ShareHal> = view
                .elements
                .into_iter()
                .map(|record| {
                    let principal_name = record.principal_name.clone();
                    let principal = HalLink {
                        href: record
                            .principal_id
                            .map(|id| format!("{api_root}/users/{id}"))
                            .unwrap_or_default(),
                        title: principal_name.clone(),
                        rel_type: None,
                        method: None,
                    };
                    let roles: Vec<HalLink> = record
                        .roles
                        .into_iter()
                        .map(|role| HalLink {
                            href: format!("{api_root}/roles/{}", role.id),
                            title: Some(role.name),
                            rel_type: None,
                            method: None,
                        })
                        .collect();
                    ShareHal {
                        type_: "Share",
                        id: record.id,
                        created_at: record.created_at,
                        updated_at: record.updated_at,
                        links: ShareLinks {
                            self_link: HalLink {
                                href: format!("{api_root}/shares/{}", record.id),
                                title: principal_name,
                                rel_type: None,
                                method: None,
                            },
                            project: HalLink {
                                href: format!("{api_root}/projects/{}", record.project_id),
                                title: Some(record.project_name),
                                rel_type: None,
                                method: None,
                            },
                            entity: HalLink {
                                href: format!("{api_root}/work_packages/{}", record.entity_id),
                                title: record.entity_title,
                                rel_type: None,
                                method: None,
                            },
                            principal,
                            roles,
                        },
                    }
                })
                .collect();
            let count = elements.len();
            let links = collection_links(
                &format!("{api_root}/shares"),
                &view.filters_json,
                view.page,
                view.page_size,
                view.total,
                view.sort_json.as_deref(),
                None,
            );
            let payload = ShareCollectionPageHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedShares { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn view_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state.service.view_detail_view(&user, parsed_id).await {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let view_id = view.id;
            let view_type = view.view_type.clone();
            let view_name = view.name.clone();
            let view_public = view.public;
            let view_starred = view.starred;
            let created_at = view.created_at;
            let updated_at = view.updated_at;
            let query_id = view.query.id;
            let query_name = view.query.name.clone();
            let project_id = view.project_id;
            let project_name = view.project_name.clone();
            let query_hal =
                query_detail_hal(view.query, &api_root, &state.config.url_root, false, "");
            let project_hal_value = view.project.map(|project| project_hal(project, &api_root));
            let links = ViewLinks {
                self_link: HalLink::new(format!("{api_root}/views/{view_id}")),
                query: HalLink {
                    href: format!("{api_root}/queries/{query_id}"),
                    title: Some(query_name),
                    rel_type: None,
                    method: None,
                },
                project: match project_id {
                    Some(project_id) => ViewProjectLink {
                        href: Some(format!("{api_root}/projects/{project_id}")),
                        title: project_name,
                    },
                    None => ViewProjectLink {
                        href: None,
                        title: None,
                    },
                },
            };
            let payload = ViewDetailHal {
                type_: view_type_name(&view_type),
                id: view_id,
                public: view_public,
                starred: view_starred,
                name: view_name,
                created_at,
                updated_at,
                embedded: ViewDetailEmbeddedHal {
                    query: query_hal,
                    project: project_hal_value,
                },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn views_list_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .views_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let elements: Vec<ViewHal> = view
                .elements
                .into_iter()
                .map(|record| {
                    let project = match record.project_id {
                        Some(project_id) => ViewProjectLink {
                            href: Some(format!("{api_root}/projects/{project_id}")),
                            title: record.project_name.clone(),
                        },
                        None => ViewProjectLink {
                            href: None,
                            title: None,
                        },
                    };
                    ViewHal {
                        type_: view_type_name(&record.view_type),
                        id: record.id,
                        public: record.public,
                        starred: record.starred,
                        name: record.name.clone(),
                        created_at: record.created_at,
                        updated_at: record.updated_at,
                        links: ViewLinks {
                            self_link: HalLink::new(format!("{api_root}/views/{}", record.id)),
                            query: HalLink {
                                href: format!("{api_root}/queries/{}", record.query_id),
                                title: Some(record.name),
                                rel_type: None,
                                method: None,
                            },
                            project,
                        },
                    }
                })
                .collect();
            let count = elements.len();
            let links = collection_links(
                &format!("{api_root}/views"),
                &view.filters_json,
                view.page,
                view.page_size,
                view.total,
                view.sort_json.as_deref(),
                None,
            );
            let payload = ViewCollectionPageHal {
                type_: "Collection",
                total: view.total,
                count,
                page_size: view.page_size,
                offset: view.page,
                embedded: EmbeddedViews { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn days_list_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .days_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let elements: Vec<DayHal> = view
                .elements
                .into_iter()
                .map(|record| day_hal(record, &api_root))
                .collect();
            let count = elements.len();
            let filters = encode_query_component(&view.filters_json);
            let payload = DayCollectionHal {
                type_: "Collection",
                total: count,
                count,
                embedded: EmbeddedDays { elements },
                links: CollectionLinks {
                    self_link: HalLink::new(format!("{api_root}/days?filters={filters}")),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn days_week_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.week_days_view(&user).await {
        Ok(views) => {
            let api_root = state.config.api_v3_root();
            let elements: Vec<WeekDayHal> = views
                .into_iter()
                .map(|view| week_day_hal(view, &api_root))
                .collect();
            let total = elements.len();
            let payload = WeekDayCollectionHal {
                type_: "Collection",
                total,
                count: total,
                embedded: EmbeddedWeekDays { elements },
                links: CollectionLinks {
                    self_link: HalLink::new(format!("{api_root}/days/week")),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn days_week_day_get(
    State(state): State<AppState>,
    Path(day): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.week_day_view(&user, &day).await {
        Ok(view) => {
            let payload = week_day_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn days_non_working_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.non_working_days_view(&user).await {
        Ok(views) => {
            let api_root = state.config.api_v3_root();
            let elements: Vec<NonWorkingDayHal> = views
                .into_iter()
                .map(|view| non_working_day_hal(view, &api_root))
                .collect();
            let total = elements.len();
            let payload = NonWorkingDayCollectionHal {
                type_: "Collection",
                total,
                count: total,
                embedded: EmbeddedNonWorkingDays { elements },
                links: CollectionLinks {
                    self_link: HalLink::new(format!("{api_root}/days/non_working?filters=%5B%5D")),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn days_non_working_day_get(
    State(state): State<AppState>,
    Path(date): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.non_working_day_view(&user, &date).await {
        Ok(view) => {
            let payload = non_working_day_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn project_types_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.project_types_view(&user, &id).await {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let elements: Vec<TypeHal> = view
                .elements
                .into_iter()
                .map(|element| type_hal(element, &api_root))
                .collect();
            let total = elements.len();
            let payload = TypeCollectionHal {
                type_: "Collection",
                total,
                count: total,
                embedded: EmbeddedTypes { elements },
                links: CollectionLinks {
                    self_link: HalLink::new(format!(
                        "{api_root}/workspaces/{}/types",
                        view.project_id
                    )),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn project_categories_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.project_categories_view(&user, &id).await {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let identifier = view
                .project_identifier
                .clone()
                .unwrap_or_else(|| view.project_id.to_string());
            let elements: Vec<CategoryHal> = view
                .elements
                .into_iter()
                .map(|element| category_hal(element, &api_root))
                .collect();
            let total = elements.len();
            let payload = CategoryCollectionHal {
                type_: "Collection",
                total,
                count: total,
                embedded: EmbeddedCategories { elements },
                links: CollectionLinks {
                    self_link: HalLink::new(format!(
                        "{api_root}/workspaces/{identifier}/categories"
                    )),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn project_versions_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let params = project_versions_query_params(raw_query.as_deref());
    let self_query = project_versions_self_query(raw_query.as_deref());
    match state
        .service
        .project_versions_view(&user, &id, params)
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let elements: Vec<VersionHal> = view
                .elements
                .into_iter()
                .map(|element| version_hal(element, &api_root))
                .collect();
            let count = elements.len();
            let method_link = |href: String, method: &str| HalLink {
                href,
                title: None,
                rel_type: None,
                method: Some(method.to_string()),
            };
            let self_href = if self_query.is_empty() {
                format!("{api_root}/workspaces/{}/versions", view.project_id)
            } else {
                format!(
                    "{api_root}/workspaces/{}/versions?{self_query}",
                    view.project_id
                )
            };
            let links = VersionCollectionLinks {
                self_link: HalLink::new(self_href),
                create_version_immediately: view
                    .can_manage_versions
                    .then(|| method_link(format!("{api_root}/versions"), "post")),
                create_version: view
                    .can_manage_versions
                    .then(|| method_link(format!("{api_root}/versions/form"), "post")),
            };
            let payload = VersionCollectionHal {
                type_: "Collection",
                total: count as i64,
                count,
                embedded: EmbeddedVersions { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn category_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state.service.category_detail_view(&user, parsed_id).await {
        Ok(view) => {
            let payload = category_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn versions_list_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .versions_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let filters_json = view.filters_json;
            let sort_json = view.sort_json;
            let elements: Vec<VersionHal> = view
                .elements
                .into_iter()
                .map(|element| version_hal(element, &api_root))
                .collect();
            let count = elements.len();
            let query_string = filters_sort_query(&filters_json, sort_json.as_deref());
            let method_link = |href: String, method: &str| HalLink {
                href,
                title: None,
                rel_type: None,
                method: Some(method.to_string()),
            };
            let links = VersionCollectionLinks {
                self_link: HalLink::new(format!("{api_root}/versions?{query_string}")),
                create_version_immediately: view
                    .can_create
                    .then(|| method_link(format!("{api_root}/versions"), "post")),
                create_version: view
                    .can_create
                    .then(|| method_link(format!("{api_root}/versions/form"), "post")),
            };
            let payload = VersionCollectionHal {
                type_: "Collection",
                total: view.total,
                count,
                embedded: EmbeddedVersions { elements },
                links,
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn version_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state.service.version_detail_view(&user, parsed_id).await {
        Ok(view) => {
            let payload = version_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn roles_list_get(
    State(state): State<AppState>,
    Query(query): Query<ListQueryRaw>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state
        .service
        .roles_list_view(&user, query.into_params())
        .await
    {
        Ok(view) => {
            let api_root = state.config.api_v3_root();
            let filters_json = view.filters_json.clone();
            let elements: Vec<RoleHal> = view
                .elements
                .into_iter()
                .map(|element| role_hal(element, &api_root))
                .collect();
            let count = elements.len();
            let href = format!(
                "{api_root}/roles?filters={}",
                encode_query_component(&filters_json)
            );
            let payload = RoleCollectionHal {
                type_: "Collection",
                total: view.total,
                count,
                embedded: EmbeddedRoles { elements },
                links: CollectionLinks {
                    self_link: HalLink::new(href),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn role_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state.service.role_detail_view(&user, parsed_id).await {
        Ok(view) => {
            let payload = role_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn users_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    if id == "me" {
        return match state.service.me_view(&user).await {
            Ok(view) => {
                let payload = user_hal(view, &state.config.api_v3_root());
                json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
            }
            Err(error) => error_response(&state.config, &error, &locale, None),
        };
    }
    let Ok(parsed_id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state.service.user_detail_view(&user, parsed_id).await {
        Ok(view) => {
            let payload = user_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn types_list_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.list_types(&user).await {
        Ok(views) => {
            let api_root = state.config.api_v3_root();
            let elements: Vec<TypeHal> = views
                .into_iter()
                .map(|view| type_hal(view, &api_root))
                .collect();
            let total = elements.len();
            let payload = TypeCollectionHal {
                type_: "Collection",
                total,
                count: total,
                embedded: EmbeddedTypes { elements },
                links: CollectionLinks {
                    self_link: HalLink::new(format!("{api_root}/types")),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn type_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state.service.get_type(&user, id).await {
        Ok(view) => {
            let payload = type_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn priorities_list_get(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    match state.service.list_priorities(&user).await {
        Ok(views) => {
            let api_root = state.config.api_v3_root();
            let elements: Vec<PriorityHal> = views
                .into_iter()
                .map(|view| priority_hal(view, &api_root))
                .collect();
            let total = elements.len();
            let payload = PriorityCollectionHal {
                type_: "Collection",
                total,
                count: total,
                embedded: EmbeddedPriorities { elements },
                links: CollectionLinks {
                    self_link: HalLink::new(format!("{api_root}/priorities")),
                },
            };
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

async fn priority_detail_get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match require_authenticated_user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let locale = resolve_locale(Some(&user), &headers, &state.config);
    let Ok(id) = id.parse::<i64>() else {
        return error_response(&state.config, &ApiError::not_found(), &locale, None);
    };
    match state.service.get_priority(&user, id).await {
        Ok(view) => {
            let payload = priority_hal(view, &state.config.api_v3_root());
            json_response(StatusCode::OK, &payload, SUCCESS_CACHE_CONTROL)
        }
        Err(error) => error_response(&state.config, &error, &locale, None),
    }
}

pub fn build_router(state: AppState) -> Router {
    let url_root = state.config.url_root.clone();
    let api_root_path = format!("{url_root}/api/v3");
    let openapi_json_path = format!("{api_root_path}/openapi.json");
    let openapi_json_slash_path = format!("{openapi_json_path}/");
    let spec_json_path = format!("{api_root_path}/spec.json");
    let spec_json_slash_path = format!("{spec_json_path}/");
    let spec_yaml_path = format!("{api_root_path}/spec.yml");
    let spec_yaml_slash_path = format!("{spec_yaml_path}/");
    let collection_path = format!("{api_root_path}/statuses");
    let detail_path = format!("{api_root_path}/statuses/{{id}}");
    let users_path = format!("{api_root_path}/users");
    let users_schema_path = format!("{api_root_path}/users/schema");
    let users_me_path = format!("{api_root_path}/users/me");
    let users_detail_path = format!("{api_root_path}/users/{{id}}");
    let user_preferences_path = format!("{api_root_path}/users/{{id}}/preferences");
    let user_working_hours_path = format!("{api_root_path}/users/{{id}}/working_hours");
    let user_working_hours_record_path =
        format!("{api_root_path}/users/{{id}}/working_hours/{{working_hours_id}}");
    let user_non_working_times_path = format!("{api_root_path}/users/{{id}}/non_working_times");
    let user_non_working_times_record_path =
        format!("{api_root_path}/users/{{id}}/non_working_times/{{non_working_time_id}}");
    let value_schema_path = format!("{api_root_path}/values/schemas/{{property}}");
    let work_package_ai_text_actions_path =
        format!("{api_root_path}/work_packages/{{id}}/ai_text_actions");
    let project_ai_text_actions_path = format!("{api_root_path}/projects/{{id}}/ai_text_actions");
    let ai_text_transform_run_path = format!("{api_root_path}/ai_text_transform_runs/{{uuid}}");
    let oauth_client_credentials_path = format!("{api_root_path}/oauth_client_credentials/{{id}}");
    let custom_field_items_path = format!("{api_root_path}/custom_fields/{{id}}/items");
    let custom_field_item_path = format!("{api_root_path}/custom_field_items/{{id}}");
    let custom_field_item_branch_path = format!("{api_root_path}/custom_field_items/{{id}}/branch");
    let capabilities_path = format!("{api_root_path}/capabilities");
    let capability_global_context_path = format!("{api_root_path}/capabilities/contexts/global");
    let actions_path = format!("{api_root_path}/actions");
    let meetings_path = format!("{api_root_path}/meetings");
    let meeting_detail_path = format!("{api_root_path}/meetings/{{id}}");
    let meetings_schema_path = format!("{api_root_path}/meetings/schema");
    let recurring_meetings_path = format!("{api_root_path}/recurring_meetings");
    let recurring_meeting_detail_path = format!("{api_root_path}/recurring_meetings/{{id}}");
    let recurring_meeting_occurrences_open_path =
        format!("{api_root_path}/recurring_meetings/{{id}}/occurrences/open");
    let recurring_meeting_occurrences_open_slash_path =
        format!("{api_root_path}/recurring_meetings/{{id}}/occurrences/open/");
    let recurring_meeting_occurrences_cancelled_path =
        format!("{api_root_path}/recurring_meetings/{{id}}/occurrences/cancelled");
    let recurring_meeting_occurrences_cancelled_slash_path =
        format!("{api_root_path}/recurring_meetings/{{id}}/occurrences/cancelled/");
    let recurring_meeting_occurrences_upcoming_path =
        format!("{api_root_path}/recurring_meetings/{{id}}/occurrences/upcoming");
    let recurring_meeting_occurrences_upcoming_slash_path =
        format!("{api_root_path}/recurring_meetings/{{id}}/occurrences/upcoming/");
    let recurring_meeting_occurrences_past_path =
        format!("{api_root_path}/recurring_meetings/{{id}}/occurrences/past");
    let recurring_meeting_occurrences_past_slash_path =
        format!("{api_root_path}/recurring_meetings/{{id}}/occurrences/past/");
    let meeting_agenda_items_path = format!("{api_root_path}/meetings/{{id}}/agenda_items");
    let meeting_agenda_item_detail_path =
        format!("{api_root_path}/meetings/{{id}}/agenda_items/{{agenda_item_id}}");
    let meeting_agenda_item_outcomes_path =
        format!("{api_root_path}/meetings/{{id}}/agenda_items/{{agenda_item_id}}/outcomes");
    let meeting_agenda_item_outcome_detail_path = format!(
        "{api_root_path}/meetings/{{id}}/agenda_items/{{agenda_item_id}}/outcomes/{{outcome_id}}"
    );
    let meeting_sections_path = format!("{api_root_path}/meetings/{{id}}/sections");
    let meeting_section_detail_path =
        format!("{api_root_path}/meetings/{{id}}/sections/{{section_id}}");
    let meeting_attachments_path = format!("{api_root_path}/meetings/{{id}}/attachments");
    let meeting_agenda_item_path = format!("{api_root_path}/meeting_agenda_items/{{id}}");
    let meeting_section_path = format!("{api_root_path}/meeting_sections/{{id}}");
    let meeting_outcome_path = format!("{api_root_path}/meeting_outcomes/{{id}}");
    let action_detail_path = format!("{api_root_path}/actions/{{*id}}");
    let ai_text_actions_path = format!("{api_root_path}/ai_text_actions");
    let revision_detail_path = format!("{api_root_path}/revisions/{{id}}");
    let custom_field_detail_path = format!("{api_root_path}/custom_fields/{{id}}");
    let custom_option_detail_path = format!("{api_root_path}/custom_options/{{id}}");
    let post_detail_path = format!("{api_root_path}/posts/{{id}}");
    let reminders_path = format!("{api_root_path}/reminders");
    let notifications_path = format!("{api_root_path}/notifications");
    let notification_detail_path = format!("{api_root_path}/notifications/{{id}}");
    let notification_details_record_path =
        format!("{api_root_path}/notifications/{{notification_id}}/details/{{id}}");
    let attachment_uploaded_path = format!("{api_root_path}/attachments/{{id}}/uploaded");
    let attachment_detail_path = format!("{api_root_path}/attachments/{{id}}");
    let grids_path = format!("{api_root_path}/grids");
    let grid_detail_path = format!("{api_root_path}/grids/{{id}}");
    let grid_attachments_path = format!("{api_root_path}/grids/{{id}}/attachments");
    let user_schema_record_path = format!("{api_root_path}/users/{{id}}/schema");
    let post_attachments_path = format!("{api_root_path}/posts/{{id}}/attachments");
    let my_preferences_path = format!("{api_root_path}/my_preferences");
    let projects_path = format!("{api_root_path}/projects");
    let projects_slash_path = format!("{projects_path}/");
    let workspaces_path = format!("{api_root_path}/workspaces");
    let workspaces_slash_path = format!("{workspaces_path}/");
    let projects_schema_path = format!("{api_root_path}/projects/schema");
    let portfolios_path = format!("{api_root_path}/portfolios");
    let portfolio_detail_path = format!("{api_root_path}/portfolios/{{id}}");
    let programs_path = format!("{api_root_path}/programs");
    let program_detail_path = format!("{api_root_path}/programs/{{id}}");
    let custom_action_detail_path = format!("{api_root_path}/custom_actions/{{id}}");
    let project_budgets_path = format!("{api_root_path}/projects/{{id}}/budgets");
    let project_sprints_path = format!("{api_root_path}/projects/{{id}}/sprints");
    let budget_detail_path = format!("{api_root_path}/budgets/{{id}}");
    let projects_available_parent_projects_path =
        format!("{api_root_path}/projects/available_parent_projects");
    let time_entries_path = format!("{api_root_path}/time_entries");
    let views_path = format!("{api_root_path}/views");
    let shares_path = format!("{api_root_path}/shares");
    let share_detail_path = format!("{api_root_path}/shares/{{id}}");
    let view_detail_path = format!("{api_root_path}/views/{{id}}");
    let days_path = format!("{api_root_path}/days");
    let day_detail_path = format!("{api_root_path}/days/{{date}}");
    let days_week_path = format!("{api_root_path}/days/week");
    let days_week_day_path = format!("{api_root_path}/days/week/{{day}}");
    let days_non_working_path = format!("{api_root_path}/days/non_working");
    let days_non_working_day_path = format!("{api_root_path}/days/non_working/{{date}}");
    let time_entries_available_projects_path =
        format!("{api_root_path}/time_entries/available_projects");
    let time_entry_schema_path = format!("{api_root_path}/time_entries/schema");
    let time_entry_detail_path = format!("{api_root_path}/time_entries/{{id}}");
    let time_entries_activity_path = format!("{api_root_path}/time_entries/activities/{{id}}");
    let query_available_projects_path = format!("{api_root_path}/queries/available_projects");
    let query_column_path = format!("{api_root_path}/queries/columns/{{id}}");
    let query_filter_path = format!("{api_root_path}/queries/filters/{{id}}");
    let query_filter_instance_schema_path =
        format!("{api_root_path}/queries/filter_instance_schemas/{{id}}");
    let query_filter_instance_schemas_path =
        format!("{api_root_path}/queries/filter_instance_schemas");
    let query_schema_path = format!("{api_root_path}/queries/schema");
    let query_group_by_path = format!("{api_root_path}/queries/group_bys/{{id}}");
    let query_operator_path = format!("{api_root_path}/queries/operators/{{id}}");
    let query_sort_by_path = format!("{api_root_path}/queries/sort_bys/{{spec}}");
    let query_detail_path = format!("{api_root_path}/queries/{{id}}");
    let query_detail_slash_path = format!("{query_detail_path}/");
    let queries_default_path = format!("{api_root_path}/queries/default");
    let queries_collection_path = format!("{api_root_path}/queries");
    let roles_path = format!("{api_root_path}/roles");
    let role_detail_path = format!("{api_root_path}/roles/{{id}}");
    let category_detail_path = format!("{api_root_path}/categories/{{id}}");
    let versions_path = format!("{api_root_path}/versions");
    let repository_branches_path = format!("{api_root_path}/repository_branches/{{id}}");
    let repository_commits_path = format!("{api_root_path}/repository_commits/{{id}}");
    let repository_issues_path = format!("{api_root_path}/repository_issues/{{id}}");
    let repository_merge_requests_path =
        format!("{api_root_path}/repository_merge_requests/{{id}}");
    let repository_pipelines_path = format!("{api_root_path}/repository_pipelines/{{id}}");
    let repository_merge_request_pipelines_path =
        format!("{api_root_path}/repository_merge_requests/{{id}}/repository_pipelines");
    let versions_schema_path = format!("{api_root_path}/versions/schema");
    let project_storages_path = format!("{api_root_path}/project_storages");
    let project_storage_detail_path = format!("{api_root_path}/project_storages/{{id}}");
    let project_storage_open_path = format!("{api_root_path}/project_storages/{{id}}/open");
    let storages_path = format!("{api_root_path}/storages");
    let storage_detail_path = format!("{api_root_path}/storages/{{storage_id}}");
    let storage_files_path = format!("{api_root_path}/storages/{{storage_id}}/files");
    let storage_open_path = format!("{api_root_path}/storages/{{storage_id}}/open");
    let storage_file_detail_path =
        format!("{api_root_path}/storages/{{storage_id}}/files/{{file_id}}");
    let file_link_download_path = format!("{api_root_path}/file_links/{{id}}/download");
    let file_link_open_path = format!("{api_root_path}/file_links/{{id}}/open");
    let capability_detail_path = format!("{api_root_path}/capabilities/{{*id}}");
    let work_package_activities_emoji_reactions_path =
        format!("{api_root_path}/work_packages/{{id}}/activities_emoji_reactions");
    let documents_path = format!("{api_root_path}/documents");
    let document_detail_path = format!("{api_root_path}/documents/{{id}}");
    let sprints_path = format!("{api_root_path}/sprints");
    let sprint_detail_path = format!("{api_root_path}/sprints/{{id}}");
    let file_link_detail_path = format!("{api_root_path}/file_links/{{id}}");
    let versions_available_projects_path = format!("{api_root_path}/versions/available_projects");
    let version_detail_path = format!("{api_root_path}/versions/{{id}}");
    let version_projects_path = format!("{api_root_path}/versions/{{id}}/projects");
    let version_workspaces_path = format!("{api_root_path}/versions/{{id}}/workspaces");
    let wiki_page_detail_path = format!("{api_root_path}/wiki_pages/{{id}}");
    let wiki_page_attachments_path = format!("{api_root_path}/wiki_pages/{{id}}/attachments");
    let news_path = format!("{api_root_path}/news");
    let news_detail_path = format!("{api_root_path}/news/{{id}}");
    let memberships_path = format!("{api_root_path}/memberships");
    let memberships_schema_path = format!("{api_root_path}/memberships/schema");
    let memberships_available_projects_path =
        format!("{api_root_path}/memberships/available_projects");
    let membership_detail_path = format!("{api_root_path}/memberships/{{id}}");
    let membership_detail_slash_path = format!("{api_root_path}/memberships/{{id}}/");
    let project_phase_definitions_path = format!("{api_root_path}/project_phase_definitions");
    let project_phase_definition_detail_path =
        format!("{api_root_path}/project_phase_definitions/{{id}}");
    let project_phase_detail_path = format!("{api_root_path}/project_phases/{{id}}");
    let oauth_application_path = format!("{api_root_path}/oauth_applications/{{id}}");
    let relations_path = format!("{api_root_path}/relations");
    let relation_detail_path = format!("{api_root_path}/relations/{{id}}");
    let labels_path = format!("{api_root_path}/labels");
    let label_detail_path = format!("{api_root_path}/labels/{{id}}");
    let principals_path = format!("{api_root_path}/principals");
    let principal_hourly_rates_path = format!("{api_root_path}/principals/{{id}}/hourly_rates");
    let principal_hourly_rate_detail_path =
        format!("{api_root_path}/principals/{{id}}/hourly_rates/{{rate_id}}");
    let principal_detail_path = format!("{api_root_path}/principals/{{id}}");
    let string_objects_path = format!("{api_root_path}/string_objects");
    let work_packages_available_projects_path =
        format!("{api_root_path}/work_packages/available_projects");
    let work_packages_collection_path = format!("{api_root_path}/work_packages");
    let work_package_available_relation_candidates_path =
        format!("{api_root_path}/work_packages/{{id}}/available_relation_candidates");
    let work_package_detail_path = format!("{api_root_path}/work_packages/{{id}}");
    let work_package_schemas_path = format!("{api_root_path}/work_packages/schemas");
    let work_package_sums_schema_path = format!("{api_root_path}/work_packages/schemas/sums");
    let work_package_schema_identifier_path =
        format!("{api_root_path}/work_packages/schemas/{{identifier}}");
    let work_package_repository_branches_path =
        format!("{api_root_path}/work_packages/{{id}}/repository_branches");
    let work_package_repository_commits_path =
        format!("{api_root_path}/work_packages/{{id}}/repository_commits");
    let work_package_repository_issues_path =
        format!("{api_root_path}/work_packages/{{id}}/repository_issues");
    let work_package_repository_merge_requests_path =
        format!("{api_root_path}/work_packages/{{id}}/repository_merge_requests");
    let work_package_file_links_path = format!("{api_root_path}/work_packages/{{id}}/file_links");
    let work_package_meeting_agenda_items_path =
        format!("{api_root_path}/work_packages/{{id}}/meeting_agenda_items");
    let work_package_available_projects_path =
        format!("{api_root_path}/work_packages/{{id}}/available_projects");
    let work_package_relations_path = format!("{api_root_path}/work_packages/{{id}}/relations");
    let work_package_watchers_path = format!("{api_root_path}/work_packages/{{id}}/watchers");
    let work_package_attachments_path = format!("{api_root_path}/work_packages/{{id}}/attachments");
    let work_package_revisions_path = format!("{api_root_path}/work_packages/{{id}}/revisions");
    let work_package_reminders_path = format!("{api_root_path}/work_packages/{{id}}/reminders");
    let work_package_available_watchers_path =
        format!("{api_root_path}/work_packages/{{id}}/available_watchers");
    let work_package_available_assignees_path =
        format!("{api_root_path}/work_packages/{{id}}/available_assignees");
    let workspace_available_assignees_path =
        format!("{api_root_path}/workspaces/{{id}}/available_assignees");
    let workspace_available_assignees_slash_path = format!("{workspace_available_assignees_path}/");
    let workspace_work_packages_path = format!("{api_root_path}/workspaces/{{id}}/work_packages");
    let workspace_work_packages_slash_path = format!("{workspace_work_packages_path}/");
    let project_work_packages_path = format!("{api_root_path}/projects/{{id}}/work_packages");
    let project_work_packages_slash_path = format!("{project_work_packages_path}/");
    let workspace_queries_default_path =
        format!("{api_root_path}/workspaces/{{id}}/queries/default");
    let workspace_queries_default_slash_path = format!("{workspace_queries_default_path}/");
    let workspace_query_schema_path = format!("{api_root_path}/workspaces/{{id}}/queries/schema");
    let workspace_query_schema_slash_path = format!("{workspace_query_schema_path}/");
    let workspace_query_filter_instance_schemas_path =
        format!("{api_root_path}/workspaces/{{id}}/queries/filter_instance_schemas");
    let workspace_query_filter_instance_schemas_slash_path =
        format!("{workspace_query_filter_instance_schemas_path}/");
    let project_queries_default_path = format!("{api_root_path}/projects/{{id}}/queries/default");
    let project_queries_default_slash_path = format!("{project_queries_default_path}/");
    let project_query_schema_path = format!("{api_root_path}/projects/{{id}}/queries/schema");
    let project_query_schema_slash_path = format!("{project_query_schema_path}/");
    let project_query_filter_instance_schemas_path =
        format!("{api_root_path}/projects/{{id}}/queries/filter_instance_schemas");
    let project_query_filter_instance_schemas_slash_path =
        format!("{project_query_filter_instance_schemas_path}/");
    let render_format_path = format!("{api_root_path}/render/{{format}}");
    let render_format_slash_path = format!("{render_format_path}/");
    let workspace_detail_path = format!("{api_root_path}/workspaces/{{id}}");
    let workspace_detail_slash_path = format!("{workspace_detail_path}/");
    let workspaces_schema_path = format!("{api_root_path}/workspaces/schema");
    let project_available_assignees_path =
        format!("{api_root_path}/projects/{{id}}/available_assignees");
    let project_available_assignees_slash_path = format!("{project_available_assignees_path}/");
    let work_package_activities_path = format!("{api_root_path}/work_packages/{{id}}/activities");
    let activity_detail_path = format!("{api_root_path}/activities/{{id}}");
    let activity_attachments_path = format!("{api_root_path}/activities/{{id}}/attachments");
    let activity_emoji_reactions_path =
        format!("{api_root_path}/activities/{{id}}/emoji_reactions");
    let groups_path = format!("{api_root_path}/groups");
    let group_detail_path = format!("{api_root_path}/groups/{{id}}");
    let placeholder_users_path = format!("{api_root_path}/placeholder_users");
    let placeholder_user_detail_path = format!("{api_root_path}/placeholder_users/{{id}}");
    let help_texts_path = format!("{api_root_path}/help_texts");
    let help_text_detail_path = format!("{api_root_path}/help_texts/{{id}}");
    let help_text_attachments_path = format!("{api_root_path}/help_texts/{{id}}/attachments");
    let types_path = format!("{api_root_path}/types");
    let type_detail_path = format!("{api_root_path}/types/{{id}}");
    let priorities_path = format!("{api_root_path}/priorities");
    let priority_detail_path = format!("{api_root_path}/priorities/{{id}}");
    let project_detail_path = format!("{api_root_path}/projects/{{id}}");
    let project_detail_slash_path = format!("{project_detail_path}/");
    let project_configuration_path = format!("{api_root_path}/projects/{{id}}/configuration");
    let project_types_path = format!("{api_root_path}/projects/{{id}}/types");
    let project_types_slash_path = format!("{project_types_path}/");
    let project_categories_path = format!("{api_root_path}/projects/{{id}}/categories");
    let project_categories_slash_path = format!("{project_categories_path}/");
    let project_labels_path = format!("{api_root_path}/projects/{{id}}/labels");
    let project_labels_slash_path = format!("{project_labels_path}/");
    let project_versions_path = format!("{api_root_path}/projects/{{id}}/versions");
    let project_versions_slash_path = format!("{project_versions_path}/");
    let workspace_types_path = format!("{api_root_path}/workspaces/{{id}}/types");
    let workspace_types_slash_path = format!("{workspace_types_path}/");
    let workspace_categories_path = format!("{api_root_path}/workspaces/{{id}}/categories");
    let workspace_categories_slash_path = format!("{workspace_categories_path}/");
    let workspace_labels_path = format!("{api_root_path}/workspaces/{{id}}/labels");
    let workspace_labels_slash_path = format!("{workspace_labels_path}/");
    let workspace_versions_path = format!("{api_root_path}/workspaces/{{id}}/versions");
    let workspace_versions_slash_path = format!("{workspace_versions_path}/");
    let configuration_path = format!("{api_root_path}/configuration");
    let project_status_path = format!("{api_root_path}/project_statuses/{{id}}");
    let login_path = format!("{url_root}/login");
    let logout_path = format!("{url_root}/logout");
    let home_path = if url_root.is_empty() {
        "/".to_string()
    } else {
        format!("{url_root}/")
    };
    let mut export_router = Router::new().route(
        &project_work_packages_path,
        get(workspace_work_packages_get),
    );
    for extension in ["csv", "xls", "pdf", "atom"] {
        export_router = export_router
            .route(
                &format!("{projects_path}.{extension}"),
                get(projects_list_get),
            )
            .route(
                &format!("{work_packages_collection_path}.{extension}"),
                get(work_packages_collection_get),
            )
            .route(
                &format!("{workspace_work_packages_path}.{extension}"),
                get(workspace_work_packages_get),
            )
            .route(
                &format!("{project_work_packages_path}.{extension}"),
                get(workspace_work_packages_get),
            )
            .route(
                &format!("{workspaces_path}.{extension}"),
                get(projects_list_get),
            );
    }
    export_router = export_router.route(
        &project_work_packages_slash_path,
        get(workspace_work_packages_get),
    );
    Router::new()
        .route(&api_root_path, get(api_root_get))
        .route(&collection_path, get(list_statuses))
        .route(&detail_path, get(get_status))
        .route(&users_path, get(users_list_get))
        .route(&users_schema_path, get(users_schema_get))
        .route(&users_me_path, get(users_me_get))
        .route(&users_detail_path, get(users_detail_get))
        .route(&user_preferences_path, get(user_preferences_get))
        .route(&user_working_hours_path, get(user_working_hours_get))
        .route(
            &user_working_hours_record_path,
            get(user_working_hours_record_get),
        )
        .route(
            &user_non_working_times_path,
            get(user_non_working_times_get),
        )
        .route(
            &user_non_working_times_record_path,
            get(user_non_working_time_record_get),
        )
        .route(&value_schema_path, get(value_schema_get))
        .route(&capabilities_path, get(capabilities_list_get))
        .route(
            &capability_global_context_path,
            get(capability_global_context_get),
        )
        .route(&ai_text_actions_path, get(ai_text_actions_get))
        .route(&actions_path, get(actions_list_get))
        .route(&repository_branches_path, get(repository_detail_get))
        .route(&repository_commits_path, get(repository_detail_get))
        .route(&repository_issues_path, get(repository_detail_get))
        .route(&repository_merge_requests_path, get(repository_detail_get))
        .route(&repository_pipelines_path, get(repository_detail_get))
        .route(
            &repository_merge_request_pipelines_path,
            get(repository_merge_request_pipelines_get),
        )
        .route(
            &work_package_repository_branches_path,
            get(work_package_repository_branches_get),
        )
        .route(
            &work_package_repository_commits_path,
            get(work_package_repository_commits_get),
        )
        .route(
            &work_package_repository_issues_path,
            get(work_package_repository_issues_get),
        )
        .route(
            &work_package_repository_merge_requests_path,
            get(work_package_repository_merge_requests_get),
        )
        .route(&project_storages_path, get(project_storages_get))
        .route(
            &project_storage_detail_path,
            get(project_storage_detail_get),
        )
        .route(&project_storage_open_path, get(project_storage_detail_get))
        .route(&storages_path, get(storages_get))
        .route(&storage_detail_path, get(storage_detail_get))
        .route(&storage_files_path, get(storage_nested_not_found_get))
        .route(&storage_open_path, get(storage_detail_get))
        .route(&storage_file_detail_path, get(storage_file_detail_get))
        .route(&file_link_download_path, get(file_link_subresource_get))
        .route(&file_link_open_path, get(file_link_subresource_get))
        .route(&capability_detail_path, get(capability_detail_get))
        .route(
            &work_package_activities_emoji_reactions_path,
            get(work_package_activities_emoji_reactions_get),
        )
        .route(&versions_schema_path, get(versions_schema_get))
        .route(&portfolios_path, get(portfolios_get))
        .route(&portfolio_detail_path, get(portfolio_or_program_detail_get))
        .route(&programs_path, get(programs_get))
        .route(&program_detail_path, get(portfolio_or_program_detail_get))
        .route(&custom_action_detail_path, get(custom_action_detail_get))
        .route(
            &notification_details_record_path,
            get(notification_details_record_get),
        )
        .route(&attachment_uploaded_path, get(attachment_uploaded_get))
        .route(&attachment_detail_path, get(attachment_detail_get))
        .route(&grids_path, get(grids_list_get))
        .route(&grid_detail_path, get(grids_detail_get))
        .route(&grid_attachments_path, get(grids_attachments_get))
        .route(&user_schema_record_path, get(user_schema_record_get))
        .route(&post_attachments_path, get(post_attachments_get))
        .route(&project_budgets_path, get(project_budgets_get))
        .route(&project_sprints_path, get(project_sprints_get))
        .route(&budget_detail_path, get(budget_detail_get))
        .route(&documents_path, get(documents_get))
        .route(&document_detail_path, get(document_detail_get))
        .route(&sprints_path, get(sprints_get))
        .route(&sprint_detail_path, get(sprint_detail_get))
        .route(&file_link_detail_path, get(file_link_detail_get))
        .route(
            &principal_hourly_rates_path,
            get(principal_hourly_rates_get),
        )
        .route(
            &principal_hourly_rate_detail_path,
            get(principal_hourly_rate_detail_get),
        )
        .route(
            &work_package_file_links_path,
            get(work_package_file_links_get),
        )
        .route(&meetings_path, get(meetings_list_get))
        .route(&meetings_schema_path, get(meetings_schema_get))
        .route(&recurring_meetings_path, get(recurring_meetings_list_get))
        .route(
            &recurring_meeting_detail_path,
            get(recurring_meeting_detail_get),
        )
        .route(
            &recurring_meeting_occurrences_open_path,
            get(recurring_meeting_occurrences_open_get),
        )
        .route(
            &recurring_meeting_occurrences_open_slash_path,
            get(recurring_meeting_occurrences_open_get),
        )
        .route(
            &recurring_meeting_occurrences_cancelled_path,
            get(recurring_meeting_occurrences_cancelled_get),
        )
        .route(
            &recurring_meeting_occurrences_cancelled_slash_path,
            get(recurring_meeting_occurrences_cancelled_get),
        )
        .route(
            &recurring_meeting_occurrences_upcoming_path,
            get(recurring_meeting_occurrences_upcoming_get),
        )
        .route(
            &recurring_meeting_occurrences_upcoming_slash_path,
            get(recurring_meeting_occurrences_upcoming_get),
        )
        .route(
            &recurring_meeting_occurrences_past_path,
            get(recurring_meeting_occurrences_past_get),
        )
        .route(
            &recurring_meeting_occurrences_past_slash_path,
            get(recurring_meeting_occurrences_past_get),
        )
        .route(&meeting_detail_path, get(meeting_detail_get))
        .route(&meeting_agenda_items_path, get(meeting_agenda_items_get))
        .route(
            &meeting_agenda_item_detail_path,
            get(meeting_agenda_item_detail_get),
        )
        .route(
            &meeting_agenda_item_outcomes_path,
            get(meeting_agenda_item_outcomes_get),
        )
        .route(
            &meeting_agenda_item_outcome_detail_path,
            get(meeting_agenda_item_outcome_detail_get),
        )
        .route(&meeting_sections_path, get(meeting_sections_get))
        .route(
            &meeting_section_detail_path,
            get(meeting_section_detail_get),
        )
        .route(&meeting_attachments_path, get(meeting_attachments_get))
        .route(&meeting_agenda_item_path, get(meeting_agenda_item_get))
        .route(&meeting_section_path, get(meeting_section_get))
        .route(&meeting_outcome_path, get(meeting_outcome_get))
        .route(&action_detail_path, get(action_detail_get))
        .route(
            &work_package_ai_text_actions_path,
            get(work_package_ai_text_actions_get),
        )
        .route(
            &project_ai_text_actions_path,
            get(project_ai_text_actions_get),
        )
        .route(
            &ai_text_transform_run_path,
            get(authenticated_not_found_get),
        )
        .route(
            &oauth_client_credentials_path,
            get(oauth_client_credentials_get),
        )
        .route(&custom_field_items_path, get(custom_field_items_get))
        .route(&custom_field_item_path, get(authenticated_not_found_get))
        .route(
            &custom_field_item_branch_path,
            get(custom_field_item_branch_get),
        )
        .route(&revision_detail_path, get(authenticated_not_found_get))
        .route(&custom_field_detail_path, get(authenticated_not_found_get))
        .route(&custom_option_detail_path, get(authenticated_not_found_get))
        .route(&post_detail_path, get(authenticated_not_found_get))
        .route(&reminders_path, get(reminders_get))
        .route(&notifications_path, get(notifications_list_get))
        .route(&notification_detail_path, get(notifications_detail_get))
        .route(&my_preferences_path, get(my_preferences_get))
        .route(&projects_path, get(projects_list_get))
        .route(&projects_slash_path, get(projects_list_get))
        .route(&workspaces_path, get(projects_list_get))
        .route(&workspaces_slash_path, get(projects_list_get))
        .route(&projects_schema_path, get(projects_schema_get))
        .route(
            &projects_available_parent_projects_path,
            get(projects_available_parent_projects_get),
        )
        .route(&time_entries_path, get(time_entries_list_get))
        .route(&views_path, get(views_list_get))
        .route(&view_detail_path, get(view_detail_get))
        .route(&shares_path, get(shares_list_get))
        .route(&share_detail_path, get(share_detail_get))
        .route(&days_path, get(days_list_get))
        .route(&days_week_path, get(days_week_get))
        .route(&days_week_day_path, get(days_week_day_get))
        .route(&days_non_working_path, get(days_non_working_get))
        .route(&days_non_working_day_path, get(days_non_working_day_get))
        .route(&day_detail_path, get(days_detail_get))
        .route(
            &time_entries_available_projects_path,
            get(time_entries_available_projects_get),
        )
        .route(&time_entry_schema_path, get(time_entry_schema_get))
        .route(&time_entry_detail_path, get(time_entry_detail_get))
        .route(&time_entries_activity_path, get(time_entries_activity_get))
        .route(
            &query_available_projects_path,
            get(query_available_projects_get),
        )
        .route(&query_column_path, get(query_column_get))
        .route(&query_filter_path, get(query_filter_get))
        .route(
            &query_filter_instance_schema_path,
            get(query_filter_instance_schema_get),
        )
        .route(
            &query_filter_instance_schemas_path,
            get(query_filter_instance_schemas_get),
        )
        .route(&query_schema_path, get(query_schema_get))
        .route(&query_group_by_path, get(query_group_by_get))
        .route(&query_operator_path, get(query_operator_get))
        .route(&query_sort_by_path, get(query_sort_by_get))
        .route(&queries_collection_path, get(queries_list_get))
        .route(&queries_default_path, get(query_default_get))
        .route(&query_detail_path, get(query_detail_get))
        .route(&query_detail_slash_path, get(query_detail_get))
        .route(&roles_path, get(roles_list_get))
        .route(&role_detail_path, get(role_detail_get))
        .route(&category_detail_path, get(category_detail_get))
        .route(&versions_path, get(versions_list_get))
        .route(
            &versions_available_projects_path,
            get(versions_available_projects_get),
        )
        .route(&version_detail_path, get(version_detail_get))
        .route(&version_projects_path, get(version_workspaces_get))
        .route(&version_workspaces_path, get(version_workspaces_get))
        .route(&wiki_page_detail_path, get(wiki_page_detail_get))
        .route(&wiki_page_attachments_path, get(wiki_page_attachments_get))
        .route(&news_path, get(news_list_get))
        .route(&news_detail_path, get(news_detail_get))
        .route(&memberships_path, get(memberships_list_get))
        .route(&memberships_schema_path, get(memberships_schema_get))
        .route(
            &memberships_available_projects_path,
            get(memberships_available_projects_get),
        )
        .route(&membership_detail_path, get(membership_detail_get))
        .route(&membership_detail_slash_path, get(membership_detail_get))
        .route(
            &project_phase_definitions_path,
            get(project_phase_definitions_list_get),
        )
        .route(
            &project_phase_definition_detail_path,
            get(project_phase_definition_detail_get),
        )
        .route(&project_phase_detail_path, get(project_phase_detail_get))
        .route(&oauth_application_path, get(oauth_application_get))
        .route(&relations_path, get(relations_list_get))
        .route(&relation_detail_path, get(relations_detail_get))
        .route(&labels_path, get(labels_list_get))
        .route(&label_detail_path, get(label_detail_get))
        .route(&principals_path, get(principals_list_get))
        .route(&principal_detail_path, get(principal_detail_get))
        .route(&string_objects_path, get(string_objects_get))
        .route(
            &work_packages_collection_path,
            get(work_packages_collection_get),
        )
        .route(
            &work_packages_available_projects_path,
            get(work_packages_available_projects_get),
        )
        .route(&work_package_schemas_path, get(work_packages_schemas_get))
        .route(
            &work_package_sums_schema_path,
            get(work_package_sums_schema_get),
        )
        .route(
            &work_package_schema_identifier_path,
            get(work_package_schema_get),
        )
        .route(
            &work_package_available_projects_path,
            get(work_package_available_projects_get),
        )
        .route(
            &work_package_available_relation_candidates_path,
            get(work_package_available_relation_candidates_get),
        )
        .route(&work_package_detail_path, get(work_package_detail_get))
        .route(
            &work_package_meeting_agenda_items_path,
            get(work_package_meeting_agenda_items_get),
        )
        .route(
            &work_package_relations_path,
            get(work_package_relations_get),
        )
        .route(&work_package_watchers_path, get(work_package_watchers_get))
        .route(
            &work_package_attachments_path,
            get(work_package_attachments_get),
        )
        .route(
            &work_package_revisions_path,
            get(work_package_revisions_get),
        )
        .route(
            &work_package_reminders_path,
            get(work_package_reminders_get),
        )
        .route(
            &work_package_available_watchers_path,
            get(work_package_available_watchers_get),
        )
        .route(
            &work_package_available_assignees_path,
            get(work_package_available_assignees_get),
        )
        .route(
            &work_package_activities_path,
            get(work_package_activities_get),
        )
        .route(&activity_detail_path, get(activity_detail_get))
        .route(&activity_attachments_path, get(activity_attachments_get))
        .route(
            &activity_emoji_reactions_path,
            get(activity_emoji_reactions_get),
        )
        .route(&groups_path, get(groups_list_get))
        .route(&group_detail_path, get(group_detail_get))
        .route(&placeholder_users_path, get(placeholder_users_list_get))
        .route(
            &placeholder_user_detail_path,
            get(placeholder_user_detail_get),
        )
        .route(&help_texts_path, get(help_texts_list_get))
        .route(&help_text_detail_path, get(help_text_detail_get))
        .route(&help_text_attachments_path, get(help_text_attachments_get))
        .route(&types_path, get(types_list_get))
        .route(&type_detail_path, get(type_detail_get))
        .route(&priorities_path, get(priorities_list_get))
        .route(&priority_detail_path, get(priority_detail_get))
        .route(&project_detail_path, get(project_detail_get))
        .route(&project_detail_slash_path, get(project_detail_get))
        .route(&project_configuration_path, get(project_configuration_get))
        .route(&project_types_path, get(project_types_get))
        .route(&project_types_slash_path, get(project_types_get))
        .route(&project_categories_path, get(project_categories_get))
        .route(&project_categories_slash_path, get(project_categories_get))
        .route(&project_labels_path, get(workspace_labels_get))
        .route(&project_labels_slash_path, get(workspace_labels_get))
        .route(&project_versions_path, get(project_versions_get))
        .route(&project_versions_slash_path, get(project_versions_get))
        .route(&workspace_types_path, get(project_types_get))
        .route(&workspace_types_slash_path, get(project_types_get))
        .route(&workspace_categories_path, get(project_categories_get))
        .route(
            &workspace_categories_slash_path,
            get(project_categories_get),
        )
        .route(&workspace_labels_path, get(workspace_labels_get))
        .route(&workspace_labels_slash_path, get(workspace_labels_get))
        .route(&workspace_versions_path, get(project_versions_get))
        .route(&workspace_versions_slash_path, get(project_versions_get))
        .route(
            &workspace_available_assignees_path,
            get(project_available_assignees_get),
        )
        .route(
            &workspace_available_assignees_slash_path,
            get(project_available_assignees_get),
        )
        .route(
            &workspace_work_packages_path,
            get(workspace_work_packages_get),
        )
        .route(
            &workspace_work_packages_slash_path,
            get(workspace_work_packages_get),
        )
        .route(
            &workspace_queries_default_path,
            get(workspace_query_default_get),
        )
        .route(
            &workspace_queries_default_slash_path,
            get(workspace_query_default_get),
        )
        .route(
            &project_queries_default_path,
            get(workspace_query_default_get),
        )
        .route(
            &project_queries_default_slash_path,
            get(workspace_query_default_get),
        )
        .route(
            &workspace_query_schema_path,
            get(workspace_query_schema_get),
        )
        .route(
            &workspace_query_schema_slash_path,
            get(workspace_query_schema_get),
        )
        .route(&project_query_schema_path, get(workspace_query_schema_get))
        .route(
            &project_query_schema_slash_path,
            get(workspace_query_schema_get),
        )
        .route(
            &workspace_query_filter_instance_schemas_path,
            get(workspace_query_filter_instance_schemas_get),
        )
        .route(
            &workspace_query_filter_instance_schemas_slash_path,
            get(workspace_query_filter_instance_schemas_get),
        )
        .route(
            &project_query_filter_instance_schemas_path,
            get(workspace_query_filter_instance_schemas_get),
        )
        .route(
            &project_query_filter_instance_schemas_slash_path,
            get(workspace_query_filter_instance_schemas_get),
        )
        .route(&render_format_path, post(render_post_any).get(fallback))
        .route(
            &render_format_slash_path,
            post(render_post_any).get(fallback),
        )
        .route(&workspace_detail_path, get(project_detail_get))
        .route(&workspace_detail_slash_path, get(project_detail_get))
        .route(&workspaces_schema_path, get(projects_schema_get))
        .route(
            &project_available_assignees_path,
            get(project_available_assignees_get),
        )
        .route(
            &project_available_assignees_slash_path,
            get(project_available_assignees_get),
        )
        .route(&configuration_path, get(config_get))
        .route(&project_status_path, get(project_status_get))
        .route(&login_path, get(login_get).post(login_post))
        .route(&logout_path, get(logout_get).post(logout_get))
        .route(&home_path, get(home_get))
        .route(&openapi_json_path, get(openapi_json_get))
        .route(&openapi_json_slash_path, get(openapi_json_get))
        .route(&spec_json_path, get(spec_json_get))
        .route(&spec_json_slash_path, get(spec_json_get))
        .route(&spec_yaml_path, get(spec_yaml_get))
        .route(&spec_yaml_slash_path, get(spec_yaml_get))
        .merge(export_router)
        .fallback(fallback)
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_relative_url_root() {
        assert_eq!(WebConfig::normalize_url_root(""), "");
        assert_eq!(WebConfig::normalize_url_root("/"), "");
        assert_eq!(WebConfig::normalize_url_root("opref/"), "/opref");
        assert_eq!(WebConfig::normalize_url_root("/opref/"), "/opref");
    }

    #[test]
    fn builds_prefixed_api_root_and_base_url() {
        let config = WebConfig {
            url_root: "/opref".into(),
            host_name: "example.test".into(),
            https: false,
            login_required: true,
            default_language: "en".into(),
            enable_test_identity: false,
        };
        assert_eq!(config.api_v3_root(), "/opref/api/v3");
        assert_eq!(config.base_url(), "http://example.test/opref");
    }

    #[test]
    fn resolves_locale_from_user_then_header_then_default() {
        let config = WebConfig {
            url_root: String::new(),
            host_name: "localhost".into(),
            https: false,
            login_required: true,
            default_language: "en".into(),
            enable_test_identity: false,
        };
        let user = UserRecord {
            id: 1,
            login: Some("u".into()),
            user_type: Some("User".into()),
            admin: false,
            status: 1,
            language: Some("de".into()),
        };
        let mut headers = HeaderMap::new();
        headers.insert(header::ACCEPT_LANGUAGE, HeaderValue::from_static("zh-CN"));
        assert_eq!(resolve_locale(Some(&user), &headers, &config), "de");
        assert_eq!(resolve_locale(None, &headers, &config), "zh-CN");
        let empty = HeaderMap::new();
        assert_eq!(resolve_locale(None, &empty, &config), "en");
    }
}
