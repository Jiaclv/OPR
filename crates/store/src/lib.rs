//! PostgreSQL repository implementation compatible with the v18.0.2 schema.

use std::collections::{BTreeSet, HashMap};

use async_trait::async_trait;
use oprs_application::{
    ActivityJournalTarget, AuthRepository, AuthSettings, CapabilityFilterCondition,
    CapabilityFilterSet, CapabilityRecord, CategoryRecord, ConfigurationSettingsRecord, DayRecord,
    GroupView, HelpTextRecord, InstanceSettings, JournalWorkPackageData, LabelNameFilter,
    LabelView, ListOrder, MeetingAgendaItemRecord, MeetingCauseRecord, MeetingListFilterSet,
    MeetingOccurrenceRecord, MeetingOutcomeRecord, MeetingParticipantFilter, MeetingRecord,
    MeetingSectionRecord, MeetingTimeFilter, MemberEntityIdFilter, MemberEntityTypeFilter,
    MemberFilterSet, MemberListFilter, MemberListOp, MemberNameFilter, MemberPrincipalTypeFilter,
    MemberProjectFilter, MemberRoleFilter, MemberStatusFilter, MembershipRecord, NewsFilterSet,
    NewsRecord, NonWorkingDayRecord, NotificationSettingRecord, NumericFilterCondition,
    OAuthApplicationRecord, PasswordUser, PhaseDefinitionView, PlaceholderUserView,
    PrincipalFilterCondition, PrincipalFilterSet, PriorityView, ProjectFilterActorIds,
    ProjectListFilter, ProjectPhaseCondition, ProjectPhaseView, ProjectRecord, ProjectTypeColumn,
    ProjectUserActionOperator, QueryExecutionFilters, QueryIdFilter, QueryIdentifierFilter,
    QueryIntegerOptionalFilter, QueryListFilters, QueryRecord, RecurringMeetingFilterSet,
    RecurringMeetingRecord, RelationFilterCondition, RelationFilterKind, RelationFilterSet,
    RelationIdFilter, RelationRecord, RelationTypeFilter, RepoError, RoleFilterSet,
    RoleGrantableFilter, RoleNameFilter, RoleTypeFilter, RoleUnitFilter, RoleView, SessionRecord,
    ShareListRecord, StatusRepository, SubprojectFilterMode, TextFilterCondition,
    TimeEntryActivityRecord, TokenLookup, TypeView, UserActionDefinition, UserListFilter,
    UserNonWorkingTimeRecord, UserPreferencesRecord, UserProfile, UserWorkingHoursRecord,
    VersionFilterSet, VersionListFilter, VersionNameFilter, VersionRecord, ViewFilterSet,
    ViewListRecord, WikiPageRecord, WorkPackageAggregate, WorkPackageChild,
    WorkPackageGroupAggregate, WorkPackageJournalRecord, WorkPackageRecord,
    WorkspaceAncestorOperator,
};
use oprs_domain::{StatusRecord, UserRecord};
use sqlx::{PgPool, Row};

#[derive(Clone)]
pub struct PgStatusRepository {
    pool: PgPool,
}

fn member_query_needs_principal(filters: &MemberFilterSet, orders: &[ListOrder]) -> bool {
    filters.name.is_some()
        || filters.any_name_attribute.is_some()
        || filters.status.is_some()
        || filters.blocked.is_some()
        || filters.group.is_some()
        || filters.group_hierarchy.is_some()
        || orders
            .iter()
            .any(|order| matches!(order.column, "name" | "mail" | "status"))
}

async fn apply_member_filter_set(
    pool: &PgPool,
    filters: &MemberFilterSet,
    conditions: &mut Vec<String>,
    binds: &mut Vec<SqlBind>,
) -> Result<(), RepoError> {
    let user_format = filters.user_format.as_str();
    let allow_email = filters.allow_email;
    let mut block_threshold = 0i64;
    let mut block_minutes = 0i64;
    if filters.blocked.is_some() {
        let rows = sqlx::query(
                "SELECT name, value FROM settings WHERE name IN ('brute_force_block_after_failed_logins', 'brute_force_block_minutes')",
            )
            .fetch_all(pool)
            .await
            .map_err(repo_error)?;
        for row in &rows {
            let name: String = row.try_get("name").map_err(repo_error)?;
            let value: Option<String> = row.try_get("value").map_err(repo_error)?;
            let parsed = value
                .as_deref()
                .and_then(|text| text.trim().parse::<i64>().ok())
                .unwrap_or(0);
            if name == "brute_force_block_after_failed_logins" {
                block_threshold = parsed;
            } else if name == "brute_force_block_minutes" {
                block_minutes = parsed;
            }
        }
    }
    if let Some(filter) = &filters.project {
        apply_member_project_filter(filter, conditions, binds);
    }
    if let Some(filter) = &filters.principal {
        apply_member_list_filter("m.user_id", filter, conditions, binds);
    }
    if let Some(filter) = &filters.name {
        let name_lower = format!("LOWER({})", user_name_expr("pu", user_format));
        apply_member_name_filter(&name_lower, filter, conditions, binds);
    }
    if let Some(filter) = &filters.any_name_attribute {
        let fields = if allow_email {
            "pu.firstname, ' ', pu.lastname, ' ', pu.lastname, ' ', pu.firstname, ' ', pu.login, ' ', pu.mail"
        } else {
            "pu.firstname, ' ', pu.lastname, ' ', pu.lastname, ' ', pu.firstname, ' ', pu.login"
        };
        let any_lower = format!("LOWER(CONCAT({fields}))");
        apply_member_name_filter(&any_lower, filter, conditions, binds);
    }
    if let Some(filter) = &filters.status {
        apply_member_status_filter(filter, conditions, binds);
    }
    if let Some(blocked) = filters.blocked {
        let threshold = next_ph(binds, SqlBind::Int(block_threshold));
        let minutes = next_ph(binds, SqlBind::Int(block_minutes));
        let clause = format!(
                "(pu.failed_login_count >= {threshold} AND pu.last_failed_login_on > NOW() - ({minutes} * INTERVAL '1 minute'))"
            );
        if blocked {
            conditions.push(clause);
        } else {
            conditions.push(format!("NOT {clause}"));
        }
    }
    if let Some(filter) = &filters.group {
        apply_member_group_filter(filter, conditions, binds);
    }
    if let Some(filter) = &filters.group_hierarchy {
        match &filter.op {
            MemberListOp::Any => {
                conditions.push("m.user_id IN (SELECT gu.user_id FROM group_users gu)".to_string())
            }
            MemberListOp::None => conditions
                .push("m.user_id NOT IN (SELECT gu.user_id FROM group_users gu)".to_string()),
            MemberListOp::In | MemberListOp::NotIn => {
                let selected: Vec<i64> =
                    filter.ids.iter().copied().filter(|id| *id != -1).collect();
                if selected.is_empty() {
                    conditions.push("1 = 0".to_string());
                } else {
                    let rows = sqlx::query(
                            "WITH RECURSIVE selected_groups(id) AS (SELECT id FROM users WHERE \"type\" = 'Group' AND id = ANY($1)), all_groups(id) AS (SELECT id FROM selected_groups UNION SELECT gd.principal_id FROM group_details gd JOIN all_groups ag ON gd.parent_id = ag.id) SELECT id FROM all_groups UNION SELECT gu.user_id FROM group_users gu WHERE gu.group_id IN (SELECT id FROM all_groups) ORDER BY id",
                        )
                        .bind(selected.as_slice())
                        .fetch_all(pool)
                        .await
                        .map_err(repo_error)?;
                    let mut ids: Vec<i64> = Vec::with_capacity(rows.len());
                    for row in &rows {
                        ids.push(row.try_get("id").map_err(repo_error)?);
                    }
                    if ids.is_empty() {
                        conditions.push("1 = 0".to_string());
                    } else {
                        let placeholders = int_in_clause_i64(&ids, binds);
                        if matches!(&filter.op, MemberListOp::In) {
                            conditions.push(format!("m.user_id IN ({placeholders})"));
                        } else {
                            conditions.push(format!("m.user_id NOT IN ({placeholders})"));
                        }
                    }
                }
            }
        }
    }
    if let Some(filter) = &filters.entity_type {
        match filter {
            MemberEntityTypeFilter::In(values) | MemberEntityTypeFilter::NotIn(values) => {
                let negated = matches!(filter, MemberEntityTypeFilter::NotIn(_));
                if values.is_empty() {
                    conditions.push(if negated {
                        "1 = 1".to_string()
                    } else {
                        "1 = 0".to_string()
                    });
                } else {
                    let placeholders = text_in_clause(values, binds);
                    if negated {
                        conditions.push(format!(
                            "(m.entity_type IS NULL OR m.entity_type NOT IN ({placeholders}))"
                        ));
                    } else if values.iter().any(|value| value == "-1") {
                        conditions.push(format!(
                            "(m.entity_type IS NULL OR m.entity_type IN ({placeholders}))"
                        ));
                    } else {
                        conditions.push(format!("m.entity_type IN ({placeholders})"));
                    }
                }
            }
            MemberEntityTypeFilter::Any => {
                conditions.push("m.entity_type IS NOT NULL".to_string());
            }
            MemberEntityTypeFilter::None => {
                conditions.push("m.entity_type IS NULL".to_string());
            }
        }
    }
    if let Some(filter) = &filters.entity_id {
        match filter {
            MemberEntityIdFilter::In(ids) | MemberEntityIdFilter::NotIn(ids) => {
                let negated = matches!(filter, MemberEntityIdFilter::NotIn(_));
                if ids.is_empty() {
                    conditions.push(if negated {
                        "1 = 1".to_string()
                    } else {
                        "1 = 0".to_string()
                    });
                } else {
                    let placeholders = int_in_clause_i64(ids, binds);
                    if negated {
                        conditions.push(format!(
                            "(m.entity_id IS NULL OR m.entity_id NOT IN ({placeholders}))"
                        ));
                    } else if ids.contains(&-1) {
                        conditions.push(format!(
                            "(m.entity_id IS NULL OR m.entity_id IN ({placeholders}))"
                        ));
                    } else {
                        conditions.push(format!("m.entity_id IN ({placeholders})"));
                    }
                }
            }
            MemberEntityIdFilter::GreaterOrEqual(value) => {
                let ph = next_ph(binds, SqlBind::Int(*value));
                conditions.push(format!("m.entity_id >= {ph}"));
            }
            MemberEntityIdFilter::LessOrEqual(value) => {
                let ph = next_ph(binds, SqlBind::Int(*value));
                conditions.push(format!("m.entity_id <= {ph}"));
            }
            MemberEntityIdFilter::Any => {
                conditions.push("m.entity_id IS NOT NULL".to_string());
            }
            MemberEntityIdFilter::None => {
                conditions.push("m.entity_id IS NULL".to_string());
            }
        }
    }
    if filters.only_project_member == Some(true) {
        conditions.push("(m.entity_type IS NULL AND m.entity_id IS NULL)".to_string());
    }
    if let Some(value) = filters.also_project_member {
        let exists = "EXISTS (SELECT 1 FROM members pm WHERE pm.user_id = m.user_id AND pm.project_id = m.project_id AND pm.entity_type IS NULL AND pm.entity_id IS NULL AND pm.id <> m.id)";
        conditions.push(if value {
            exists.to_string()
        } else {
            format!("NOT {exists}")
        });
    }
    if let Some(filter) = &filters.role {
        match filter {
            MemberRoleFilter::In(ids) | MemberRoleFilter::NotIn(ids) => {
                let negated = matches!(filter, MemberRoleFilter::NotIn(_));
                if ids.is_empty() {
                    conditions.push(if negated {
                        "1 = 1".to_string()
                    } else {
                        "1 = 0".to_string()
                    });
                } else {
                    let placeholders = int_in_clause_i64(ids, binds);
                    if negated {
                        conditions.push(format!(
                                "EXISTS (SELECT 1 FROM member_roles mr WHERE mr.member_id = m.id AND (mr.role_id IS NULL OR mr.role_id NOT IN ({placeholders})))"
                            ));
                    } else if ids.contains(&-1) {
                        conditions.push(format!(
                                "EXISTS (SELECT 1 FROM member_roles mr WHERE mr.member_id = m.id AND (mr.role_id IS NULL OR mr.role_id IN ({placeholders})))"
                            ));
                    } else {
                        conditions.push(format!(
                                "EXISTS (SELECT 1 FROM member_roles mr WHERE mr.member_id = m.id AND mr.role_id IN ({placeholders}))"
                            ));
                    }
                }
            }
            MemberRoleFilter::Any => {
                conditions.push(
                        "EXISTS (SELECT 1 FROM member_roles mr WHERE mr.member_id = m.id AND mr.role_id IS NOT NULL)"
                            .to_string(),
                    );
            }
            MemberRoleFilter::None => {
                conditions.push(
                        "EXISTS (SELECT 1 FROM member_roles mr WHERE mr.member_id = m.id AND mr.role_id IS NULL)"
                            .to_string(),
                    );
            }
        }
    }
    if let Some(filter) = &filters.principal_type {
        match filter {
            MemberPrincipalTypeFilter::In(values) | MemberPrincipalTypeFilter::NotIn(values) => {
                let negated = matches!(filter, MemberPrincipalTypeFilter::NotIn(_));
                if values.is_empty() {
                    conditions.push(if negated {
                        "1 = 1".to_string()
                    } else {
                        "1 = 0".to_string()
                    });
                } else {
                    let placeholders = text_in_clause(values, binds);
                    if negated {
                        conditions.push(format!(
                                "EXISTS (SELECT 1 FROM users pu WHERE pu.id = m.user_id AND (pu.type IS NULL OR pu.type NOT IN ({placeholders})))"
                            ));
                    } else if values.iter().any(|value| value == "-1") {
                        conditions.push(format!(
                                "EXISTS (SELECT 1 FROM users pu WHERE pu.id = m.user_id AND (pu.type IS NULL OR pu.type IN ({placeholders})))"
                            ));
                    } else {
                        conditions.push(format!(
                                "EXISTS (SELECT 1 FROM users pu WHERE pu.id = m.user_id AND pu.type IN ({placeholders}))"
                            ));
                    }
                }
            }
        }
    }
    if let Some(from) = filters.created_at_from.as_deref() {
        let ph = next_ph(binds, SqlBind::Text(from.to_string()));
        conditions.push(format!(
            "m.created_at >= (({ph}::date)::timestamp AT TIME ZONE 'UTC')"
        ));
    }
    if let Some(to) = filters.created_at_to.as_deref() {
        let ph = next_ph(binds, SqlBind::Text(to.to_string()));
        if filters.created_at_end_of_day_upper {
            conditions.push(format!(
                "m.created_at <= ((({ph}::date)::timestamp AT TIME ZONE 'UTC') + INTERVAL '1 day')"
            ));
        } else {
            conditions.push(format!(
                "m.created_at <= (({ph}::date)::timestamp AT TIME ZONE 'UTC')"
            ));
        }
    }
    if let Some(from) = filters.updated_at_from.as_deref() {
        let ph = next_ph(binds, SqlBind::Text(from.to_string()));
        conditions.push(format!(
            "m.updated_at >= (({ph}::date)::timestamp AT TIME ZONE 'UTC')"
        ));
    }
    if let Some(to) = filters.updated_at_to.as_deref() {
        let ph = next_ph(binds, SqlBind::Text(to.to_string()));
        if filters.updated_at_end_of_day_upper {
            conditions.push(format!(
                "m.updated_at <= ((({ph}::date)::timestamp AT TIME ZONE 'UTC') + INTERVAL '1 day')"
            ));
        } else {
            conditions.push(format!(
                "m.updated_at <= (({ph}::date)::timestamp AT TIME ZONE 'UTC')"
            ));
        }
    }
    Ok(())
}

impl PgStatusRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    async fn brute_force_settings(&self) -> Result<(i64, i64), RepoError> {
        let mut block_threshold = 0i64;
        let mut block_minutes = 0i64;
        let rows = sqlx::query(
            "SELECT name, value FROM settings WHERE name IN ('brute_force_block_after_failed_logins', 'brute_force_block_minutes')",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        for row in &rows {
            let name: String = row.try_get("name").map_err(repo_error)?;
            let value: Option<String> = row.try_get("value").map_err(repo_error)?;
            let parsed = value
                .as_deref()
                .and_then(|text| text.trim().parse::<i64>().ok())
                .unwrap_or(0);
            if name == "brute_force_block_after_failed_logins" {
                block_threshold = parsed;
            } else if name == "brute_force_block_minutes" {
                block_minutes = parsed;
            }
        }
        Ok((block_threshold, block_minutes))
    }
}

fn repo_error(error: sqlx::Error) -> RepoError {
    RepoError::new(error.to_string())
}

fn escape_like_term(term: &str) -> String {
    term.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn user_name_expr(alias: &str, user_format: &str) -> String {
    match user_format {
        "firstname" => format!("{alias}.firstname"),
        "lastname_firstname" | "lastname_comma_firstname" => {
            format!("CONCAT({alias}.lastname, ' ', {alias}.firstname)")
        }
        "lastname_n_firstname" => format!("CONCAT({alias}.lastname, {alias}.firstname)"),
        "username" => format!("{alias}.login"),
        _ => format!("CONCAT({alias}.firstname, ' ', {alias}.lastname)"),
    }
}

fn apply_user_list_filters(
    filters: &[UserListFilter],
    user_format: &str,
    block_threshold: i64,
    block_minutes: i64,
    conditions: &mut Vec<String>,
    binds: &mut Vec<SqlBind>,
) {
    let name_expr = user_name_expr("u", user_format);
    let any_name_expr = "LOWER(CONCAT(u.firstname, ' ', u.lastname, ' ', u.lastname, ' ', u.firstname, ' ', u.login, ' ', u.mail))";
    for filter in filters {
        match filter {
            UserListFilter::StatusIn(ids) => {
                if ids.is_empty() {
                    conditions.push("1 = 0".to_string());
                } else {
                    conditions.push(format!("u.status IN ({})", int_in_clause(ids, binds)));
                }
            }
            UserListFilter::StatusNotIn(ids) => {
                if !ids.is_empty() {
                    conditions.push(format!("u.status NOT IN ({})", int_in_clause(ids, binds)));
                }
            }
            UserListFilter::LoginEquals(values) => {
                if values.is_empty() {
                    conditions.push("1 = 0".to_string());
                } else {
                    conditions.push(format!("u.login IN ({})", text_in_clause(values, binds)));
                }
            }
            UserListFilter::LoginNotEquals(values) => {
                if !values.is_empty() {
                    conditions.push(format!(
                        "(u.login IS NULL OR u.login NOT IN ({}))",
                        text_in_clause(values, binds)
                    ));
                }
            }
            UserListFilter::LoginContains(values) => {
                conditions.push(contains_all_clause("u.login", values, binds));
            }
            UserListFilter::LoginNotContains(values) => {
                let inner = contains_all_clause("u.login", values, binds);
                conditions.push(format!("(NOT ({inner}) OR u.login IS NULL)"));
            }
            UserListFilter::NameEquals(values) => {
                if values.is_empty() {
                    conditions.push("1 = 0".to_string());
                } else {
                    let lowered = format!("LOWER({name_expr})");
                    let left: Vec<String> = values
                        .iter()
                        .map(|value| next_ph(binds, SqlBind::Text(value.to_lowercase())))
                        .collect();
                    let right: Vec<String> = values
                        .iter()
                        .map(|value| next_ph(binds, SqlBind::Text(value.to_lowercase())))
                        .collect();
                    conditions.push(format!(
                        "({lowered} IN ({}) OR unaccent({lowered}) IN ({}))",
                        left.join(", "),
                        right.join(", ")
                    ));
                }
            }
            UserListFilter::NameNotEquals(values) => {
                if !values.is_empty() {
                    let lowered = format!("LOWER({name_expr})");
                    let left: Vec<String> = values
                        .iter()
                        .map(|value| next_ph(binds, SqlBind::Text(value.to_lowercase())))
                        .collect();
                    let right: Vec<String> = values
                        .iter()
                        .map(|value| next_ph(binds, SqlBind::Text(value.to_lowercase())))
                        .collect();
                    conditions.push(format!(
                        "({lowered} NOT IN ({}) AND unaccent({lowered}) NOT IN ({}))",
                        left.join(", "),
                        right.join(", ")
                    ));
                }
            }
            UserListFilter::NameContains(value) => {
                let pattern = format!("%{}%", value.to_lowercase());
                let ph = next_ph(binds, SqlBind::Text(pattern));
                conditions.push(format!("unaccent(LOWER({name_expr})) LIKE unaccent({ph})"));
            }
            UserListFilter::NameNotContains(value) => {
                let pattern = format!("%{}%", value.to_lowercase());
                let ph = next_ph(binds, SqlBind::Text(pattern));
                conditions.push(format!(
                    "unaccent(LOWER({name_expr})) NOT LIKE unaccent({ph})"
                ));
            }
            UserListFilter::AnyNameContains(value) => {
                let pattern = format!("%{}%", value.to_lowercase());
                let ph = next_ph(binds, SqlBind::Text(pattern));
                conditions.push(format!("unaccent({any_name_expr}) LIKE unaccent({ph})"));
            }
            UserListFilter::AnyNameNotContains(value) => {
                let pattern = format!("%{}%", value.to_lowercase());
                let ph = next_ph(binds, SqlBind::Text(pattern));
                conditions.push(format!("unaccent({any_name_expr}) NOT LIKE unaccent({ph})"));
            }
            UserListFilter::MemberIn(ids) => {
                if ids.is_empty() {
                    conditions.push("1 = 0".to_string());
                } else {
                    conditions.push(format!(
                            "u.id IN (SELECT user_id FROM members WHERE project_id IN ({}) AND entity_type IS NULL AND entity_id IS NULL)",
                            int_in_clause_i64(ids, binds)
                        ));
                }
            }
            UserListFilter::MemberNotIn(ids) => {
                if ids.is_empty() {
                    conditions.push("1 = 1".to_string());
                } else {
                    conditions.push(format!(
                            "u.id NOT IN (SELECT user_id FROM members WHERE project_id IN ({}) AND entity_type IS NULL AND entity_id IS NULL)",
                            int_in_clause_i64(ids, binds)
                        ));
                }
            }
            UserListFilter::MemberAny => {
                conditions.push(
                        "u.id IN (SELECT user_id FROM members WHERE project_id IS NOT NULL AND entity_type IS NULL AND entity_id IS NULL)"
                            .to_string(),
                    );
            }
            UserListFilter::MemberNone => {
                conditions.push(
                        "u.id NOT IN (SELECT user_id FROM members WHERE project_id IS NOT NULL AND entity_type IS NULL AND entity_id IS NULL)"
                            .to_string(),
                    );
            }
            UserListFilter::GroupIn(ids) => {
                if ids.is_empty() {
                    conditions.push("1 = 0".to_string());
                } else {
                    conditions.push(format!(
                        "u.id IN (SELECT user_id FROM group_users WHERE group_id IN ({}))",
                        int_in_clause_i64(ids, binds)
                    ));
                }
            }
            UserListFilter::GroupNotIn(ids) => {
                if ids.is_empty() {
                    conditions.push("1 = 1".to_string());
                } else {
                    conditions.push(format!(
                        "u.id NOT IN (SELECT user_id FROM group_users WHERE group_id IN ({}))",
                        int_in_clause_i64(ids, binds)
                    ));
                }
            }
            UserListFilter::GroupAny => {
                conditions.push("u.id IN (SELECT user_id FROM group_users)".to_string());
            }
            UserListFilter::GroupNone => {
                conditions.push("u.id NOT IN (SELECT user_id FROM group_users)".to_string());
            }
            UserListFilter::BlockedEquals(blocked) => {
                let threshold = next_ph(binds, SqlBind::Int(block_threshold));
                let minutes = next_ph(binds, SqlBind::Int(block_minutes));
                let clause = format!(
                        "(u.failed_login_count >= {threshold} AND u.last_failed_login_on > NOW() - ({minutes} * INTERVAL '1 minute'))"
                    );
                if *blocked {
                    conditions.push(clause);
                } else {
                    conditions.push(format!("NOT {clause}"));
                }
            }
            UserListFilter::ConsentedAtFrom(value) => {
                let ph = next_ph(binds, SqlBind::Text(value.clone()));
                conditions.push(format!(
                    "u.consented_at >= (({ph}::date)::timestamp AT TIME ZONE 'UTC')"
                ));
            }
            UserListFilter::ConsentedAtTo(value, end_of_day_upper) => {
                let ph = next_ph(binds, SqlBind::Text(value.clone()));
                if *end_of_day_upper {
                    conditions.push(format!(
                            "u.consented_at <= ((({ph}::date)::timestamp AT TIME ZONE 'UTC') + INTERVAL '1 day')"
                        ));
                } else {
                    conditions.push(format!(
                        "u.consented_at <= (({ph}::date)::timestamp AT TIME ZONE 'UTC')"
                    ));
                }
            }
        }
    }
}

fn user_list_join_sql(orders: &[ListOrder]) -> &'static str {
    if orders.iter().any(|order| order.column == "group") {
        " JOIN group_users gu ON gu.user_id = u.id JOIN users groups_users ON groups_users.id = gu.group_id"
    } else {
        ""
    }
}

fn user_list_order_sql(orders: &[ListOrder], user_format: &str) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(orders.len() + 1);
    let mut has_id = false;
    for order in orders {
        if order.column == "id" {
            has_id = true;
        }
        let direction = if order.descending { "DESC" } else { "ASC" };
        if order.column == "name" {
            let expr = match user_format {
                "firstname" => "u.firstname".to_string(),
                "lastname_firstname" | "lastname_comma_firstname" | "lastname_n_firstname" => {
                    "concat_ws(' ', u.lastname, u.firstname)".to_string()
                }
                "username" => "u.login".to_string(),
                _ => "concat_ws(' ', u.firstname, u.lastname)".to_string(),
            };
            parts.push(format!("LOWER({expr}) {direction}"));
        } else if order.column == "group" {
            parts.push(format!("groups_users.lastname {direction}"));
        } else {
            parts.push(format!("u.{} {direction}", order.column));
        }
    }
    if !has_id {
        parts.push("u.id DESC".to_string());
    }
    parts.join(", ")
}

fn apply_principal_filters(
    filters: &PrincipalFilterSet,
    user_format: &str,
    include_email: bool,
    conditions: &mut Vec<String>,
    binds: &mut Vec<SqlBind>,
) {
    let name_expr = user_name_expr("u", user_format);
    let any_fields = if include_email {
        "u.firstname, ' ', u.lastname, ' ', u.lastname, ' ', u.firstname, ' ', u.login, ' ', u.mail"
    } else {
        "u.firstname, ' ', u.lastname, ' ', u.lastname, ' ', u.firstname, ' ', u.login"
    };
    let any_expr = format!("LOWER(CONCAT({any_fields}))");
    for condition in &filters.conditions {
        match condition {
            PrincipalFilterCondition::NameEquals(values) => {
                if values.is_empty() {
                    conditions.push("1 = 0".to_string());
                } else {
                    let lowered = format!("LOWER({name_expr})");
                    let left: Vec<String> = values
                        .iter()
                        .map(|value| next_ph(binds, SqlBind::Text(value.to_lowercase())))
                        .collect();
                    let right: Vec<String> = values
                        .iter()
                        .map(|value| next_ph(binds, SqlBind::Text(value.to_lowercase())))
                        .collect();
                    conditions.push(format!(
                        "({lowered} IN ({}) OR unaccent({lowered}) IN ({}))",
                        left.join(", "),
                        right.join(", ")
                    ));
                }
            }
            PrincipalFilterCondition::NameNotEquals(values) => {
                if !values.is_empty() {
                    let lowered = format!("LOWER({name_expr})");
                    let left: Vec<String> = values
                        .iter()
                        .map(|value| next_ph(binds, SqlBind::Text(value.to_lowercase())))
                        .collect();
                    let right: Vec<String> = values
                        .iter()
                        .map(|value| next_ph(binds, SqlBind::Text(value.to_lowercase())))
                        .collect();
                    conditions.push(format!(
                        "({lowered} NOT IN ({}) AND unaccent({lowered}) NOT IN ({}))",
                        left.join(", "),
                        right.join(", ")
                    ));
                }
            }
            PrincipalFilterCondition::NameContains(value) => {
                let pattern = format!("%{}%", value.to_lowercase());
                let ph = next_ph(binds, SqlBind::Text(pattern));
                conditions.push(format!("unaccent(LOWER({name_expr})) LIKE unaccent({ph})"));
            }
            PrincipalFilterCondition::NameNotContains(value) => {
                let pattern = format!("%{}%", value.to_lowercase());
                let ph = next_ph(binds, SqlBind::Text(pattern));
                conditions.push(format!(
                    "unaccent(LOWER({name_expr})) NOT LIKE unaccent({ph})"
                ));
            }
            PrincipalFilterCondition::AnyNameContains(value) => {
                let pattern = format!("%{}%", value.to_lowercase());
                let ph = next_ph(binds, SqlBind::Text(pattern));
                conditions.push(format!("unaccent({any_expr}) LIKE unaccent({ph})"));
            }
            PrincipalFilterCondition::AnyNameNotContains(value) => {
                let pattern = format!("%{}%", value.to_lowercase());
                let ph = next_ph(binds, SqlBind::Text(pattern));
                conditions.push(format!("unaccent({any_expr}) NOT LIKE unaccent({ph})"));
            }
            PrincipalFilterCondition::IdIn(ids) => {
                if ids.is_empty() {
                    conditions.push("1 = 0".to_string());
                } else {
                    conditions.push(format!("u.id IN ({})", int_in_clause_i64(ids, binds)));
                }
            }
            PrincipalFilterCondition::IdNotIn(ids) => {
                if ids.is_empty() {
                    conditions.push("1 = 1".to_string());
                } else {
                    conditions.push(format!(
                        "(u.id IS NULL OR u.id NOT IN ({}))",
                        int_in_clause_i64(ids, binds)
                    ));
                }
            }
            PrincipalFilterCondition::TypeIn(values) => {
                if values.is_empty() {
                    conditions.push("1 = 0".to_string());
                } else {
                    conditions.push(format!("u.\"type\" IN ({})", text_in_clause(values, binds)));
                }
            }
            PrincipalFilterCondition::TypeNotIn(values) => {
                if values.is_empty() {
                    conditions.push("1 = 1".to_string());
                } else {
                    conditions.push(format!(
                        "u.\"type\" NOT IN ({})",
                        text_in_clause(values, binds)
                    ));
                }
            }
            PrincipalFilterCondition::StatusIn(ids) => {
                if ids.is_empty() {
                    conditions.push("1 = 0".to_string());
                } else {
                    let placeholders = int_in_clause_i64(ids, binds);
                    if ids.contains(&-1) {
                        conditions.push(format!(
                            "(u.status IS NULL OR u.status IN ({placeholders}))"
                        ));
                    } else {
                        conditions.push(format!("u.status IN ({placeholders})"));
                    }
                }
            }
            PrincipalFilterCondition::StatusNotIn(ids) => {
                if ids.is_empty() {
                    conditions.push("1 = 1".to_string());
                } else {
                    let placeholders = int_in_clause_i64(ids, binds);
                    conditions.push(format!(
                        "(u.status IS NULL OR u.status NOT IN ({placeholders}))"
                    ));
                }
            }
            PrincipalFilterCondition::MemberAny => {
                conditions.push(
                    "EXISTS (SELECT 1 FROM members pm WHERE pm.user_id = u.id AND pm.entity_type IS NULL AND pm.entity_id IS NULL AND pm.project_id IS NOT NULL)"
                        .to_string(),
                );
            }
            PrincipalFilterCondition::AccessAny => {
                conditions.push(
                    "EXISTS (SELECT 1 FROM members pm WHERE pm.user_id = u.id AND pm.project_id IS NOT NULL)"
                        .to_string(),
                );
            }
            PrincipalFilterCondition::MemberIn(ids) => {
                if ids.is_empty() {
                    conditions.push("1 = 0".to_string());
                } else {
                    let placeholders = int_in_clause_i64(ids, binds);
                    conditions.push(format!(
                        "u.id IN (SELECT pm.user_id FROM members pm WHERE pm.entity_type IS NULL AND pm.entity_id IS NULL AND pm.project_id IN ({placeholders}))"
                    ));
                }
            }
            PrincipalFilterCondition::MemberNotIn(ids) => {
                if ids.is_empty() {
                    conditions.push("1 = 1".to_string());
                } else {
                    let placeholders = int_in_clause_i64(ids, binds);
                    conditions.push(format!(
                        "(u.id IS NULL OR u.id NOT IN (SELECT pm.user_id FROM members pm WHERE pm.entity_type IS NULL AND pm.entity_id IS NULL AND pm.project_id IN ({placeholders})))"
                    ));
                }
            }
            PrincipalFilterCondition::AccessIn(ids) => {
                if ids.is_empty() {
                    conditions.push("1 = 0".to_string());
                } else {
                    let placeholders = int_in_clause_i64(ids, binds);
                    conditions.push(format!(
                        "u.id IN (SELECT pm.user_id FROM members pm WHERE pm.project_id IN ({placeholders}))"
                    ));
                }
            }
            PrincipalFilterCondition::AccessNotIn(ids) => {
                if ids.is_empty() {
                    conditions.push("1 = 1".to_string());
                } else {
                    let placeholders = int_in_clause_i64(ids, binds);
                    conditions.push(format!(
                        "(u.id IS NULL OR u.id NOT IN (SELECT pm.user_id FROM members pm WHERE pm.project_id IN ({placeholders})))"
                    ));
                }
            }
            PrincipalFilterCondition::InvitableIn(ids) => {
                if ids.is_empty() {
                    conditions.push("1 = 0".to_string());
                } else {
                    let placeholders = int_in_clause_i64(ids, binds);
                    conditions.push(format!(
                        "u.id IN (SELECT pm.user_id FROM members pm JOIN member_roles mr ON mr.member_id = pm.id JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission = 'view_meetings' WHERE pm.entity_type IS NULL AND pm.entity_id IS NULL AND pm.project_id IN ({placeholders}))"
                    ));
                }
            }
            PrincipalFilterCondition::InvitableNotIn(ids) => {
                if ids.is_empty() {
                    conditions.push("1 = 1".to_string());
                } else {
                    let placeholders = int_in_clause_i64(ids, binds);
                    conditions.push(format!(
                        "(u.id IS NULL OR u.id NOT IN (SELECT pm.user_id FROM members pm JOIN member_roles mr ON mr.member_id = pm.id JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission = 'view_meetings' WHERE pm.entity_type IS NULL AND pm.entity_id IS NULL AND pm.project_id IN ({placeholders})))"
                    ));
                }
            }
            PrincipalFilterCondition::MentionableWorkPackageIn(ids, negated) => {
                if ids.is_empty() {
                    conditions.push(if *negated { "1 = 1" } else { "1 = 0" }.to_string());
                } else {
                    let placeholders = int_in_clause_i64(ids, binds);
                    let clause = format!(
                        "EXISTS (SELECT 1 FROM members pm WHERE pm.user_id = u.id AND ((pm.entity_type IS NULL AND pm.entity_id IS NULL AND pm.project_id IN (SELECT wp.project_id FROM work_packages wp WHERE wp.id IN ({placeholders}))) OR (pm.entity_type = 'WorkPackage' AND pm.entity_id IN ({placeholders}) AND pm.project_id IS NOT NULL AND EXISTS (SELECT 1 FROM member_roles mr JOIN roles r ON r.id = mr.role_id WHERE mr.member_id = pm.id AND r.builtin IN (4, 5)))))"
                    );
                    if *negated {
                        conditions.push(format!("NOT {clause}"));
                    } else {
                        conditions.push(clause);
                    }
                }
            }
            PrincipalFilterCondition::InternalMentionableIn(wp_id, negated) => {
                let wp_ph = next_ph(binds, SqlBind::Int(*wp_id));
                let clause = format!(
                    "EXISTS (SELECT 1 FROM members pm JOIN member_roles mr ON mr.member_id = pm.id JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission = 'view_internal_comments' WHERE pm.user_id = u.id AND pm.entity_type IS NULL AND pm.entity_id IS NULL AND pm.project_id = (SELECT wp.project_id FROM work_packages wp WHERE wp.id = {wp_ph}))"
                );
                if *negated {
                    conditions.push(format!("NOT {clause}"));
                } else {
                    conditions.push(clause);
                }
            }
        }
    }
}

fn principal_order_sql(orders: &[ListOrder], user_format: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut has_id = false;
    for order in orders {
        let direction = if order.descending { "DESC" } else { "ASC" };
        if order.column == "id" {
            has_id = true;
            parts.push(format!("u.id {direction}"));
        } else if order.column == "name" {
            let concat = user_name_expr("u", user_format);
            parts.push(format!(
                "CASE WHEN u.\"type\" = 'User' THEN LOWER({concat}) WHEN u.\"type\" != 'User' THEN LOWER(u.lastname) END {direction}"
            ));
        } else {
            parts.push(format!("u.{} {direction}", order.column));
        }
    }
    if !has_id {
        parts.push("u.id DESC".to_string());
    }
    parts.join(", ")
}

fn user_action_capabilities_sql(
    actions: &[UserActionDefinition],
    binds: &mut Vec<SqlBind>,
) -> String {
    let mut rows: Vec<String> = Vec::with_capacity(actions.len());
    for action in actions {
        let id_ph = next_ph(binds, SqlBind::Text(action.id.clone()));
        let permission_ph = next_ph(binds, SqlBind::Text(action.permission.clone()));
        let global_ph = next_ph(binds, SqlBind::Bool(action.global));
        let module_sql = match &action.module {
            Some(module) => next_ph(binds, SqlBind::Text(module.clone())),
            None => "NULL::text".to_string(),
        };
        let grant_ph = next_ph(binds, SqlBind::Bool(action.grant_to_admin));
        let public_ph = next_ph(binds, SqlBind::Bool(action.public));
        rows.push(format!(
            "({id_ph}::text, {permission_ph}::text, {global_ph}::boolean, {module_sql}, {grant_ph}::boolean, {public_ph}::boolean)"
        ));
    }
    let values_sql = if rows.is_empty() {
        "(SELECT NULL::text, NULL::text, false::boolean, NULL::text, false::boolean, false::boolean WHERE false) AS t(id, permission, global, module, grant_to_admin, \"public\")".to_string()
    } else {
        format!(
            "(VALUES {}) AS t(id, permission, global, module, grant_to_admin, \"public\")",
            rows.join(", ")
        )
    };
    let actions_sql = format!(
        "SELECT id, permission, global, module, grant_to_admin, \"public\" FROM {values_sql}"
    );
    format!(
        "(SELECT DISTINCT actions.id AS action, users.id AS principal_id, projects.id AS context_id \
         FROM ({actions_sql}) actions \
         LEFT OUTER JOIN role_permissions ON role_permissions.permission = actions.permission \
         LEFT OUTER JOIN roles ON roles.id = role_permissions.role_id OR actions.\"public\" \
         LEFT OUTER JOIN member_roles ON member_roles.role_id = roles.id \
         LEFT OUTER JOIN members ON members.id = member_roles.member_id AND members.entity_type IS NULL AND members.entity_id IS NULL \
         JOIN users ON users.id = members.user_id \
         LEFT OUTER JOIN projects ON projects.id = members.project_id \
         LEFT OUTER JOIN enabled_modules ON enabled_modules.project_id = projects.id AND actions.module = enabled_modules.name \
         WHERE (projects.active AND (enabled_modules.project_id IS NOT NULL OR actions.module IS NULL)) \
            OR (projects.id IS NULL AND actions.global) \
         UNION \
         SELECT DISTINCT actions.id AS action, users.id AS principal_id, projects.id AS context_id \
         FROM ({actions_sql}) actions \
         LEFT JOIN role_permissions ON role_permissions.permission = actions.permission \
         JOIN roles ON (roles.id = role_permissions.role_id OR actions.\"public\") AND roles.builtin = 1 \
         JOIN users ON 1 = 1 \
         JOIN projects ON projects.active = true AND (projects.public = true AND NOT EXISTS (SELECT 1 FROM members WHERE members.project_id = projects.id AND members.user_id = users.id AND members.entity_type IS NULL AND members.entity_id IS NULL LIMIT 1)) \
         LEFT OUTER JOIN enabled_modules ON enabled_modules.project_id = projects.id AND actions.module = enabled_modules.name \
         WHERE enabled_modules.project_id IS NOT NULL OR actions.module IS NULL \
         UNION \
         SELECT DISTINCT actions.id AS action, users.id AS principal_id, projects.id AS context_id \
         FROM ({actions_sql}) actions \
         LEFT JOIN role_permissions ON role_permissions.permission = actions.permission \
         JOIN roles ON (roles.id = role_permissions.role_id OR actions.\"public\") AND roles.builtin = 2 \
         JOIN users ON users.type = 'AnonymousUser' \
         JOIN projects ON projects.active = true AND projects.public = true \
         LEFT OUTER JOIN enabled_modules ON enabled_modules.project_id = projects.id AND actions.module = enabled_modules.name \
         WHERE enabled_modules.project_id IS NOT NULL OR actions.module IS NULL \
         UNION \
         SELECT DISTINCT actions.id AS action, users.id AS principal_id, projects.id AS context_id \
         FROM ({actions_sql}) actions \
         JOIN users ON users.admin = true AND actions.grant_to_admin = true \
         LEFT OUTER JOIN projects ON projects.active = true AND NOT actions.global \
         LEFT OUTER JOIN enabled_modules ON enabled_modules.project_id = projects.id AND actions.module = enabled_modules.name \
         WHERE (projects.id IS NOT NULL AND (enabled_modules.project_id IS NOT NULL OR actions.module IS NULL)) OR actions.global) capabilities"
    )
}

fn append_capability_filter_conditions(
    filters: &CapabilityFilterSet,
    binds: &mut Vec<SqlBind>,
    conditions: &mut Vec<String>,
) {
    for condition in &filters.conditions {
        match condition {
            CapabilityFilterCondition::PrincipalIn { ids, include_null } => {
                if ids.is_empty() {
                    conditions.push("1 = 0".to_string());
                } else {
                    let placeholders = int_in_clause_i64(ids, binds);
                    if *include_null {
                        conditions.push(format!(
                            "(capabilities.principal_id IS NULL OR capabilities.principal_id IN ({placeholders}))"
                        ));
                    } else {
                        conditions.push(format!("capabilities.principal_id IN ({placeholders})"));
                    }
                }
            }
            CapabilityFilterCondition::PrincipalNotIn(ids) => {
                if ids.is_empty() {
                    conditions.push("1 = 1".to_string());
                } else {
                    let placeholders = int_in_clause_i64(ids, binds);
                    conditions.push(format!(
                        "(capabilities.principal_id IS NULL OR capabilities.principal_id NOT IN ({placeholders}))"
                    ));
                }
            }
            CapabilityFilterCondition::PrincipalGreaterOrEqual(value) => {
                let ph = next_ph(binds, SqlBind::Int(*value));
                conditions.push(format!("capabilities.principal_id >= {ph}"));
            }
            CapabilityFilterCondition::PrincipalLessOrEqual(value) => {
                let ph = next_ph(binds, SqlBind::Int(*value));
                conditions.push(format!("capabilities.principal_id <= {ph}"));
            }
            CapabilityFilterCondition::PrincipalAny => {
                conditions.push("capabilities.principal_id IS NOT NULL".to_string());
            }
            CapabilityFilterCondition::PrincipalNone => {
                conditions.push("capabilities.principal_id IS NULL".to_string());
            }
            CapabilityFilterCondition::ContextIn(values) => {
                let parts: Vec<String> = values
                    .iter()
                    .map(|value| match value {
                        Some(id) => {
                            let ph = next_ph(binds, SqlBind::Int(*id));
                            format!("capabilities.context_id = {ph}")
                        }
                        None => "capabilities.context_id IS NULL".to_string(),
                    })
                    .collect();
                if parts.is_empty() {
                    conditions.push("1 = 0".to_string());
                } else {
                    conditions.push(format!("({})", parts.join(" OR ")));
                }
            }
            CapabilityFilterCondition::ContextNotIn(values) => {
                let parts: Vec<String> = values
                    .iter()
                    .map(|value| match value {
                        Some(id) => {
                            let ph = next_ph(binds, SqlBind::Int(*id));
                            format!("NOT capabilities.context_id = {ph}")
                        }
                        None => "NOT capabilities.context_id IS NULL".to_string(),
                    })
                    .collect();
                if parts.is_empty() {
                    conditions.push("1 = 1".to_string());
                } else {
                    conditions.push(format!("({})", parts.join(" AND ")));
                }
            }
            CapabilityFilterCondition::ActionIn(values) => {
                let parts: Vec<String> = values
                    .iter()
                    .map(|value| {
                        let ph = next_ph(binds, SqlBind::Text(value.clone()));
                        format!("capabilities.action = {ph}")
                    })
                    .collect();
                if parts.is_empty() {
                    conditions.push("1 = 0".to_string());
                } else {
                    conditions.push(format!("({})", parts.join(" OR ")));
                }
            }
            CapabilityFilterCondition::ActionNotIn(values) => {
                let parts: Vec<String> = values
                    .iter()
                    .map(|value| {
                        let ph = next_ph(binds, SqlBind::Text(value.clone()));
                        format!("NOT capabilities.action = {ph}")
                    })
                    .collect();
                if parts.is_empty() {
                    conditions.push("1 = 1".to_string());
                } else {
                    conditions.push(format!("({})", parts.join(" AND ")));
                }
            }
            CapabilityFilterCondition::IdIn(identifiers) => {
                let parts: Vec<String> = identifiers
                    .iter()
                    .map(|identifier| {
                        let action_ph =
                            next_ph(binds, SqlBind::Text(identifier.action.clone()));
                        let principal_ph = next_ph(binds, SqlBind::Int(identifier.principal_id));
                        let context_sql = match identifier.context_id {
                            Some(context_id) => {
                                let ph = next_ph(binds, SqlBind::Int(context_id));
                                format!("capabilities.context_id = {ph}")
                            }
                            None => "capabilities.context_id IS NULL".to_string(),
                        };
                        format!(
                            "(capabilities.action = {action_ph} AND capabilities.principal_id = {principal_ph} AND {context_sql})"
                        )
                    })
                    .collect();
                if parts.is_empty() {
                    conditions.push("1 = 0".to_string());
                } else {
                    conditions.push(format!("({})", parts.join(" OR ")));
                }
            }
            CapabilityFilterCondition::IdNotIn(identifiers) => {
                let parts: Vec<String> = identifiers
                    .iter()
                    .map(|identifier| {
                        let action_ph =
                            next_ph(binds, SqlBind::Text(identifier.action.clone()));
                        let principal_ph = next_ph(binds, SqlBind::Int(identifier.principal_id));
                        let context_sql = match identifier.context_id {
                            Some(context_id) => {
                                let ph = next_ph(binds, SqlBind::Int(context_id));
                                format!("capabilities.context_id = {ph}")
                            }
                            None => "capabilities.context_id IS NULL".to_string(),
                        };
                        format!(
                            "(capabilities.action = {action_ph} AND capabilities.principal_id = {principal_ph} AND {context_sql})"
                        )
                    })
                    .collect();
                if parts.is_empty() {
                    conditions.push("1 = 1".to_string());
                } else {
                    conditions.push(format!("(NOT {})", parts.join(" AND NOT ")));
                }
            }
        }
    }
}

#[derive(Clone)]
enum SqlBind {
    Int(i64),
    Bool(bool),
    Text(String),
}

fn next_ph(binds: &mut Vec<SqlBind>, value: SqlBind) -> String {
    binds.push(value);
    format!("${}", binds.len())
}

fn int_in_clause(values: &[i32], binds: &mut Vec<SqlBind>) -> String {
    if values.is_empty() {
        return "NULL".to_string();
    }
    values
        .iter()
        .map(|value| next_ph(binds, SqlBind::Int(i64::from(*value))))
        .collect::<Vec<_>>()
        .join(", ")
}

fn int_in_clause_i64(values: &[i64], binds: &mut Vec<SqlBind>) -> String {
    if values.is_empty() {
        return "NULL".to_string();
    }
    values
        .iter()
        .map(|value| next_ph(binds, SqlBind::Int(*value)))
        .collect::<Vec<_>>()
        .join(", ")
}

fn text_in_clause(values: &[String], binds: &mut Vec<SqlBind>) -> String {
    if values.is_empty() {
        return "NULL".to_string();
    }
    values
        .iter()
        .map(|value| next_ph(binds, SqlBind::Text(value.clone())))
        .collect::<Vec<_>>()
        .join(", ")
}

fn apply_member_list_filter(
    column: &str,
    filter: &MemberListFilter,
    conditions: &mut Vec<String>,
    binds: &mut Vec<SqlBind>,
) {
    match filter.op {
        MemberListOp::In => {
            if filter.ids.is_empty() {
                conditions.push("1 = 0".to_string());
            } else {
                let placeholders = int_in_clause_i64(&filter.ids, binds);
                conditions.push(format!("{column} IN ({placeholders})"));
            }
        }
        MemberListOp::NotIn => {
            if !filter.ids.is_empty() {
                let placeholders = int_in_clause_i64(&filter.ids, binds);
                conditions.push(format!("{column} NOT IN ({placeholders})"));
            }
        }
        MemberListOp::Any => conditions.push(format!("{column} IS NOT NULL")),
        MemberListOp::None => conditions.push(format!("{column} IS NULL")),
    }
}

fn apply_member_project_filter(
    filter: &MemberProjectFilter,
    conditions: &mut Vec<String>,
    binds: &mut Vec<SqlBind>,
) {
    let list_filter = MemberListFilter {
        op: filter.op.clone(),
        ids: filter.ids.clone(),
    };
    if filter.global {
        let mut clauses = vec!["m.project_id IS NULL".to_string()];
        if !filter.ids.is_empty() {
            let mut extra = Vec::new();
            apply_member_list_filter("m.project_id", &list_filter, &mut extra, binds);
            clauses.extend(extra);
        }
        conditions.push(format!("({})", clauses.join(" OR ")));
    } else {
        apply_member_list_filter("m.project_id", &list_filter, conditions, binds);
    }
}

fn principal_name_expr(alias: &str, user_format: &str) -> String {
    match user_format {
        "firstname" => format!("{alias}.firstname"),
        "lastname_firstname" | "lastname_comma_firstname" | "lastname_n_firstname" => {
            format!("concat_ws(' ', {alias}.lastname, {alias}.firstname)")
        }
        "username" => format!("{alias}.login"),
        _ => format!("concat_ws(' ', {alias}.firstname, {alias}.lastname)"),
    }
}

fn member_order_by_sql(orders: &[ListOrder], user_format: &str) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(orders.len() + 1);
    let mut has_id = false;
    for order in orders {
        let direction = if order.descending { "DESC" } else { "ASC" };
        match order.column {
            "id" => {
                has_id = true;
                parts.push(format!("m.id {direction}"));
            }
            "created_at" => parts.push(format!("m.created_at {direction}")),
            "updated_at" => parts.push(format!("m.updated_at {direction}")),
            "name" => {
                let expr = principal_name_expr("pu", user_format);
                parts.push(format!(
                    "CASE WHEN pu.\"type\" = 'User' THEN LOWER({expr}) WHEN pu.\"type\" != 'User' THEN LOWER(pu.lastname) END {direction}"
                ));
            }
            "mail" => {
                if order.descending {
                    parts.push("NULLIF(pu.mail, '') DESC NULLS LAST".to_string());
                } else {
                    parts.push("NULLIF(pu.mail, '') NULLS LAST".to_string());
                }
            }
            "status" => parts.push(format!("pu.status {direction}")),
            other => parts.push(format!("m.{other} {direction}")),
        }
    }
    if !has_id {
        parts.push("m.id DESC".to_string());
    }
    parts.join(", ")
}

fn apply_member_name_filter(
    name_lower: &str,
    filter: &MemberNameFilter,
    conditions: &mut Vec<String>,
    binds: &mut Vec<SqlBind>,
) {
    match filter {
        MemberNameFilter::Equals(values) => {
            if values.is_empty() {
                conditions.push("1 = 0".to_string());
            } else {
                let left: Vec<String> = values
                    .iter()
                    .map(|value| next_ph(binds, SqlBind::Text(value.to_lowercase())))
                    .collect();
                let right: Vec<String> = values
                    .iter()
                    .map(|value| next_ph(binds, SqlBind::Text(value.to_lowercase())))
                    .collect();
                conditions.push(format!(
                    "({name_lower} IN ({}) OR unaccent({name_lower}) IN ({}))",
                    left.join(", "),
                    right.join(", ")
                ));
            }
        }
        MemberNameFilter::NotEquals(values) => {
            if !values.is_empty() {
                let left: Vec<String> = values
                    .iter()
                    .map(|value| next_ph(binds, SqlBind::Text(value.to_lowercase())))
                    .collect();
                let right: Vec<String> = values
                    .iter()
                    .map(|value| next_ph(binds, SqlBind::Text(value.to_lowercase())))
                    .collect();
                conditions.push(format!(
                    "({name_lower} NOT IN ({}) AND unaccent({name_lower}) NOT IN ({}))",
                    left.join(", "),
                    right.join(", ")
                ));
            }
        }
        MemberNameFilter::Contains(value) => {
            let pattern = format!("%{}%", value.to_lowercase());
            let placeholder = next_ph(binds, SqlBind::Text(pattern));
            conditions.push(format!(
                "unaccent({name_lower}) LIKE unaccent({placeholder})"
            ));
        }
        MemberNameFilter::NotContains(value) => {
            let pattern = format!("%{}%", value.to_lowercase());
            let placeholder = next_ph(binds, SqlBind::Text(pattern));
            conditions.push(format!(
                "unaccent({name_lower}) NOT LIKE unaccent({placeholder})"
            ));
        }
    }
}

fn apply_member_group_filter(
    filter: &MemberListFilter,
    conditions: &mut Vec<String>,
    binds: &mut Vec<SqlBind>,
) {
    match filter.op {
        MemberListOp::In => {
            if filter.ids.is_empty() {
                conditions.push("1 = 0".to_string());
            } else {
                let placeholders = int_in_clause_i64(&filter.ids, binds);
                conditions.push(format!(
                    "m.user_id IN (SELECT gu.user_id FROM group_users gu WHERE gu.group_id IN ({placeholders}))"
                ));
            }
        }
        MemberListOp::NotIn => {
            if !filter.ids.is_empty() {
                let placeholders = int_in_clause_i64(&filter.ids, binds);
                conditions.push(format!(
                    "m.user_id NOT IN (SELECT gu.user_id FROM group_users gu WHERE gu.group_id IN ({placeholders}))"
                ));
            }
        }
        MemberListOp::Any => {
            conditions.push("m.user_id IN (SELECT gu.user_id FROM group_users gu)".to_string())
        }
        MemberListOp::None => {
            conditions.push("m.user_id NOT IN (SELECT gu.user_id FROM group_users gu)".to_string())
        }
    }
}

fn apply_member_status_filter(
    filter: &MemberStatusFilter,
    conditions: &mut Vec<String>,
    binds: &mut Vec<SqlBind>,
) {
    if !filter.negated {
        if filter.ids.is_empty() {
            conditions.push("1 = 0".to_string());
        } else {
            let placeholders = int_in_clause(&filter.ids, binds);
            conditions.push(format!("pu.status IN ({placeholders})"));
        }
    } else if filter.has_null {
        conditions.push("1 = 0".to_string());
    } else if !filter.ids.is_empty() {
        let placeholders = int_in_clause(&filter.ids, binds);
        conditions.push(format!("pu.status NOT IN ({placeholders})"));
    } else {
        conditions.push("1 = 0".to_string());
    }
}

fn work_package_visible_exists(
    binds: &mut Vec<SqlBind>,
    viewer: &UserRecord,
    wp_id_column: &str,
) -> String {
    let clause = project_permission_visibility_clause(binds, viewer, "view_work_packages");
    let uid_ph = next_ph(binds, SqlBind::Int(viewer.id));
    format!(
        "EXISTS (SELECT 1 FROM work_packages w JOIN projects p ON p.id = w.project_id WHERE w.id = {wp_id_column} AND p.active = true AND EXISTS (SELECT 1 FROM enabled_modules em WHERE em.project_id = p.id AND em.name = 'work_package_tracking') AND ({clause} OR EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission = 'view_work_packages' WHERE m.user_id = {uid_ph} AND m.project_id = p.id AND m.entity_type = 'WorkPackage' AND m.entity_id = w.id)))"
    )
}

fn label_view_from_row(row: &sqlx::postgres::PgRow) -> Result<LabelView, RepoError> {
    Ok(LabelView {
        id: row.try_get("id").map_err(repo_error)?,
        name: row.try_get("name").map_err(repo_error)?,
        created_at: row.try_get("created_at_iso").map_err(repo_error)?,
        updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
    })
}

fn relation_record_from_row(row: &sqlx::postgres::PgRow) -> Result<RelationRecord, RepoError> {
    Ok(RelationRecord {
        id: row.try_get("id").map_err(repo_error)?,
        from_id: row.try_get("from_id").map_err(repo_error)?,
        from_subject: row.try_get("from_subject").map_err(repo_error)?,
        from_project_id: row.try_get("from_project_id").map_err(repo_error)?,
        to_id: row.try_get("to_id").map_err(repo_error)?,
        to_subject: row.try_get("to_subject").map_err(repo_error)?,
        relation_type: row.try_get("relation_type").map_err(repo_error)?,
        lag: row.try_get("lag").map_err(repo_error)?,
        description: row.try_get("description").map_err(repo_error)?,
    })
}

fn work_package_record_from_row(
    row: &sqlx::postgres::PgRow,
) -> Result<WorkPackageRecord, RepoError> {
    Ok(WorkPackageRecord {
        id: row.try_get("id").map_err(repo_error)?,
        subject: row.try_get("subject").map_err(repo_error)?,
        description: row.try_get("description").map_err(repo_error)?,
        project_id: row.try_get("project_id").map_err(repo_error)?,
        type_id: row.try_get("type_id").map_err(repo_error)?,
        status_id: row.try_get("status_id").map_err(repo_error)?,
        priority_id: row.try_get("priority_id").map_err(repo_error)?,
        author_id: row.try_get("author_id").map_err(repo_error)?,
        assigned_to_id: row.try_get("assigned_to_id").map_err(repo_error)?,
        responsible_id: row.try_get("responsible_id").map_err(repo_error)?,
        category_id: row.try_get("category_id").map_err(repo_error)?,
        lock_version: row.try_get("lock_version").map_err(repo_error)?,
        schedule_manually: row.try_get("schedule_manually").map_err(repo_error)?,
        start_date: row.try_get("start_date").map_err(repo_error)?,
        due_date: row.try_get("due_date").map_err(repo_error)?,
        derived_start_date: row.try_get("derived_start_date").map_err(repo_error)?,
        derived_due_date: row.try_get("derived_due_date").map_err(repo_error)?,
        duration: row.try_get("duration").map_err(repo_error)?,
        estimated_hours: row.try_get("estimated_hours").map_err(repo_error)?,
        derived_estimated_hours: row.try_get("derived_estimated_hours").map_err(repo_error)?,
        remaining_hours: row.try_get("remaining_hours").map_err(repo_error)?,
        derived_remaining_hours: row.try_get("derived_remaining_hours").map_err(repo_error)?,
        done_ratio: row.try_get("done_ratio").map_err(repo_error)?,
        derived_done_ratio: row.try_get("derived_done_ratio").map_err(repo_error)?,
        ignore_non_working_days: row.try_get("ignore_non_working_days").map_err(repo_error)?,
        parent_id: row.try_get("parent_id").map_err(repo_error)?,
        position: row.try_get("position").map_err(repo_error)?,
        story_points: row.try_get("story_points").map_err(repo_error)?,
        created_at: row.try_get("created_at_iso").map_err(repo_error)?,
        updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
    })
}

const WORK_PACKAGE_SELECT: &str = "SELECT w.id, w.subject, w.description, w.project_id, w.type_id, w.status_id, w.priority_id, w.author_id, w.assigned_to_id, w.responsible_id, w.category_id, w.lock_version::int4 AS lock_version, w.schedule_manually, to_char(w.start_date, 'YYYY-MM-DD') AS start_date, to_char(w.due_date, 'YYYY-MM-DD') AS due_date, to_char((SELECT LEAST(MIN(d.start_date), MIN(d.due_date)) FROM work_package_hierarchies h JOIN work_packages d ON d.id = h.descendant_id WHERE h.ancestor_id = w.id AND h.generations > 0), 'YYYY-MM-DD') AS derived_start_date, to_char((SELECT GREATEST(MAX(d.start_date), MAX(d.due_date)) FROM work_package_hierarchies h JOIN work_packages d ON d.id = h.descendant_id WHERE h.ancestor_id = w.id AND h.generations > 0), 'YYYY-MM-DD') AS derived_due_date, w.duration::int4 AS duration, w.estimated_hours::float8 AS estimated_hours, w.derived_estimated_hours::float8 AS derived_estimated_hours, w.remaining_hours::float8 AS remaining_hours, w.derived_remaining_hours::float8 AS derived_remaining_hours, w.done_ratio::int4 AS done_ratio, w.derived_done_ratio::int4 AS derived_done_ratio, w.ignore_non_working_days, w.parent_id, w.position::int4 AS position, w.story_points::float8 AS story_points, to_char(w.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(w.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM work_packages w";

const WORK_PACKAGE_JOURNAL_SELECT: &str = "SELECT j.id, j.journable_id, j.user_id, j.version::int4 AS version, j.notes, j.restricted, j.cause::text AS cause_text, to_char(j.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(j.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso, wj.id AS data_id, wj.type_id, wj.project_id, wj.subject, wj.description, to_char(wj.due_date, 'YYYY-MM-DD') AS due_date, wj.status_id, wj.assigned_to_id, wj.priority_id, wj.author_id, wj.done_ratio::int4 AS done_ratio, wj.estimated_hours::float8 AS estimated_hours, to_char(wj.start_date, 'YYYY-MM-DD') AS start_date, wj.parent_id, wj.schedule_manually, wj.duration::int4 AS duration, wj.ignore_non_working_days, wj.remaining_hours::float8 AS remaining_hours FROM journals j LEFT JOIN work_package_journals wj ON wj.id = j.data_id AND j.data_type = 'Journal::WorkPackageJournal'";

fn work_package_journal_record_from_row(
    row: &sqlx::postgres::PgRow,
) -> Result<WorkPackageJournalRecord, RepoError> {
    let cause_text: Option<String> = row.try_get("cause_text").map_err(repo_error)?;
    let cause = cause_text
        .as_deref()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok());
    let data_id: Option<i64> = row.try_get("data_id").map_err(repo_error)?;
    let data = if data_id.is_some() {
        Some(JournalWorkPackageData {
            type_id: row.try_get("type_id").map_err(repo_error)?,
            project_id: row.try_get("project_id").map_err(repo_error)?,
            subject: row.try_get("subject").map_err(repo_error)?,
            description: row.try_get("description").map_err(repo_error)?,
            due_date: row.try_get("due_date").map_err(repo_error)?,
            status_id: row.try_get("status_id").map_err(repo_error)?,
            assigned_to_id: row.try_get("assigned_to_id").map_err(repo_error)?,
            priority_id: row.try_get("priority_id").map_err(repo_error)?,
            author_id: row.try_get("author_id").map_err(repo_error)?,
            done_ratio: row.try_get("done_ratio").map_err(repo_error)?,
            estimated_hours: row.try_get("estimated_hours").map_err(repo_error)?,
            start_date: row.try_get("start_date").map_err(repo_error)?,
            parent_id: row.try_get("parent_id").map_err(repo_error)?,
            schedule_manually: row.try_get("schedule_manually").map_err(repo_error)?,
            duration: row.try_get("duration").map_err(repo_error)?,
            ignore_non_working_days: row.try_get("ignore_non_working_days").map_err(repo_error)?,
            remaining_hours: row.try_get("remaining_hours").map_err(repo_error)?,
        })
    } else {
        None
    };
    Ok(WorkPackageJournalRecord {
        id: row.try_get("id").map_err(repo_error)?,
        work_package_id: row.try_get("journable_id").map_err(repo_error)?,
        user_id: row.try_get("user_id").map_err(repo_error)?,
        version: row.try_get("version").map_err(repo_error)?,
        notes: row.try_get("notes").map_err(repo_error)?,
        restricted: row.try_get("restricted").map_err(repo_error)?,
        cause,
        created_at: row.try_get("created_at_iso").map_err(repo_error)?,
        updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
        data,
    })
}

fn help_text_visibility_sql(viewer: &UserRecord) -> String {
    if viewer.active_admin() {
        "TRUE".to_string()
    } else {
        "(attribute_name NOT LIKE 'custom_field_%')".to_string()
    }
}

fn help_text_from_row(row: &sqlx::postgres::PgRow) -> Result<HelpTextRecord, RepoError> {
    let raw_type: String = row.try_get("type").map_err(repo_error)?;
    let scope = raw_type
        .rsplit("::")
        .next()
        .unwrap_or(raw_type.as_str())
        .to_string();
    Ok(HelpTextRecord {
        id: row.try_get("id").map_err(repo_error)?,
        attribute_name: row.try_get("attribute_name").map_err(repo_error)?,
        caption: row.try_get("caption").map_err(repo_error)?,
        scope,
        help_text: row
            .try_get::<Option<String>, _>("help_text")
            .map_err(repo_error)?
            .unwrap_or_default(),
    })
}

fn phase_definition_from_row(
    row: &sqlx::postgres::PgRow,
) -> Result<PhaseDefinitionView, RepoError> {
    Ok(PhaseDefinitionView {
        id: row.try_get("id").map_err(repo_error)?,
        name: row.try_get("name").map_err(repo_error)?,
        start_gate: row.try_get("start_gate").map_err(repo_error)?,
        start_gate_name: row.try_get("start_gate_name").map_err(repo_error)?,
        finish_gate: row.try_get("finish_gate").map_err(repo_error)?,
        finish_gate_name: row.try_get("finish_gate_name").map_err(repo_error)?,
        created_at: row.try_get("created_at_iso").map_err(repo_error)?,
        updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
    })
}

fn project_phase_from_row(row: &sqlx::postgres::PgRow) -> Result<ProjectPhaseView, RepoError> {
    Ok(ProjectPhaseView {
        id: row.try_get("id").map_err(repo_error)?,
        name: row.try_get("name").map_err(repo_error)?,
        active: row.try_get("active").map_err(repo_error)?,
        created_at: row.try_get("created_at_iso").map_err(repo_error)?,
        updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
        definition_id: row.try_get("definition_id").map_err(repo_error)?,
        definition_name: row.try_get("definition_name").map_err(repo_error)?,
        project_id: row.try_get("project_id").map_err(repo_error)?,
        project_name: row.try_get("project_name").map_err(repo_error)?,
    })
}

fn member_visibility_clause(binds: &mut Vec<SqlBind>, viewer: &UserRecord) -> String {
    if viewer.active_admin() {
        return "TRUE".to_string();
    }
    let anon_ph = next_ph(binds, SqlBind::Bool(viewer.is_anonymous()));
    let view_members = project_permission_visibility_clause(binds, viewer, "view_members");
    let view_shared =
        project_permission_visibility_clause(binds, viewer, "view_shared_work_packages");
    let wp_visible = work_package_visible_exists(binds, viewer, "m.entity_id");
    format!(
        "(NOT {anon_ph}::boolean AND ((m.entity_type IS NULL AND m.entity_id IS NULL AND EXISTS (SELECT 1 FROM projects p WHERE p.id = m.project_id AND {view_members})) OR (m.entity_type = 'WorkPackage' AND EXISTS (SELECT 1 FROM projects p WHERE p.id = m.project_id AND {view_shared}) AND {wp_visible})))"
    )
}

fn membership_record_from_row(row: &sqlx::postgres::PgRow) -> Result<MembershipRecord, RepoError> {
    Ok(MembershipRecord {
        id: row.try_get("id").map_err(repo_error)?,
        project_id: row.try_get("project_id").map_err(repo_error)?,
        project_name: row.try_get("project_name").map_err(repo_error)?,
        user_id: row.try_get("user_id").map_err(repo_error)?,
        created_at: row.try_get("created_at_iso").map_err(repo_error)?,
        updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
    })
}

fn project_permission_visibility_clause(
    binds: &mut Vec<SqlBind>,
    viewer: &UserRecord,
    permission: &str,
) -> String {
    let admin_ph = next_ph(binds, SqlBind::Bool(viewer.active_admin()));
    let uid_ph = next_ph(binds, SqlBind::Int(viewer.id));
    let anon_ph = next_ph(binds, SqlBind::Bool(viewer.is_anonymous()));
    format!(
        "(({admin_ph}::boolean AND p.active = true) OR ({anon_ph}::boolean AND p.active = true AND p.public = true AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = '{permission}' WHERE r.builtin = 2)) OR (NOT {anon_ph}::boolean AND p.active = true AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission = '{permission}' WHERE m.user_id = {uid_ph} AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL) OR (p.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = {uid_ph} AND m2.project_id = p.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = '{permission}' WHERE r.builtin = 1)))))"
    )
}

fn wiki_page_record_from_row(row: &sqlx::postgres::PgRow) -> Result<WikiPageRecord, RepoError> {
    Ok(WikiPageRecord {
        id: row.try_get("id").map_err(repo_error)?,
        title: row.try_get("title").map_err(repo_error)?,
        project_id: row.try_get("project_id").map_err(repo_error)?,
        project_name: row.try_get("project_name").map_err(repo_error)?,
    })
}

fn news_record_from_row(row: &sqlx::postgres::PgRow) -> Result<NewsRecord, RepoError> {
    Ok(NewsRecord {
        id: row.try_get("id").map_err(repo_error)?,
        project_id: row.try_get("project_id").map_err(repo_error)?,
        project_name: row.try_get("project_name").map_err(repo_error)?,
        author_id: row.try_get("author_id").map_err(repo_error)?,
        title: row.try_get("title").map_err(repo_error)?,
        summary: row.try_get("summary").map_err(repo_error)?,
        description: row.try_get("description").map_err(repo_error)?,
        created_at: row.try_get("created_at_iso").map_err(repo_error)?,
        updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
    })
}

fn version_visibility_clause(binds: &mut Vec<SqlBind>, viewer: &UserRecord) -> String {
    let admin_ph = next_ph(binds, SqlBind::Bool(viewer.active_admin()));
    let uid_ph = next_ph(binds, SqlBind::Int(viewer.id));
    let anon_ph = next_ph(binds, SqlBind::Bool(viewer.is_anonymous()));
    format!(
        "(({admin_ph}::boolean AND p.active = true) OR ({anon_ph}::boolean AND p.active = true AND p.public = true AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN ('view_work_packages', 'manage_versions') WHERE r.builtin = 2)) OR (NOT {anon_ph}::boolean AND p.active = true AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission IN ('view_work_packages', 'manage_versions') WHERE m.user_id = {uid_ph} AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL) OR (p.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = {uid_ph} AND m2.project_id = p.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN ('view_work_packages', 'manage_versions') WHERE r.builtin = 1)))) OR v.sharing = 'system')"
    )
}

fn version_record_from_row(row: &sqlx::postgres::PgRow) -> Result<VersionRecord, RepoError> {
    Ok(VersionRecord {
        id: row.try_get("id").map_err(repo_error)?,
        project_id: row.try_get("project_id").map_err(repo_error)?,
        project_name: row.try_get("project_name").map_err(repo_error)?,
        name: row.try_get("name").map_err(repo_error)?,
        description: row.try_get("description").map_err(repo_error)?,
        start_date: row.try_get("start_date").map_err(repo_error)?,
        end_date: row.try_get("end_date").map_err(repo_error)?,
        status: row.try_get("status").map_err(repo_error)?,
        sharing: row.try_get("sharing").map_err(repo_error)?,
        created_at: row.try_get("created_at_iso").map_err(repo_error)?,
        updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
    })
}

fn escape_like(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn contains_all_clause(column: &str, values: &[String], binds: &mut Vec<SqlBind>) -> String {
    let Some(first) = values.first() else {
        return "1 = 0".to_string();
    };
    let tokens: Vec<String> = first
        .split_whitespace()
        .map(|token| {
            let escaped = token
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            let ph = next_ph(binds, SqlBind::Text(format!("%{escaped}%")));
            format!("{column} ILIKE {ph}")
        })
        .collect();
    if tokens.is_empty() {
        "1 = 0".to_string()
    } else {
        tokens.join(" AND ")
    }
}

fn project_latest_activity_sql(alias: &str) -> String {
    format!(
        "(SELECT MAX(activity.updated_at) FROM (SELECT project_id, MAX(updated_at) AS updated_at FROM work_packages WHERE updated_at IS NOT NULL GROUP BY project_id UNION ALL SELECT id AS project_id, MAX(updated_at) AS updated_at FROM projects WHERE updated_at IS NOT NULL GROUP BY id UNION ALL SELECT repositories.project_id AS project_id, MAX(changesets.committed_on) AS updated_at FROM repositories LEFT OUTER JOIN changesets ON repositories.id = changesets.repository_id WHERE changesets.committed_on IS NOT NULL GROUP BY repositories.project_id UNION ALL SELECT project_id, MAX(updated_at) AS updated_at FROM news WHERE updated_at IS NOT NULL GROUP BY project_id UNION ALL SELECT wikis.project_id AS project_id, MAX(wiki_pages.updated_at) AS updated_at FROM wikis LEFT OUTER JOIN wiki_pages ON wikis.id = wiki_pages.wiki_id WHERE wiki_pages.updated_at IS NOT NULL GROUP BY wikis.project_id UNION ALL SELECT forums.project_id AS project_id, MAX(messages.updated_at) AS updated_at FROM forums LEFT OUTER JOIN messages ON forums.id = messages.forum_id WHERE messages.updated_at IS NOT NULL GROUP BY forums.project_id) activity WHERE activity.project_id = {alias}.id)"
    )
}

fn order_by_sql(orders: &[ListOrder], alias: &str) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(orders.len() + 1);
    let mut has_id = false;
    for order in orders {
        if order.column == "id" {
            has_id = true;
        }
        if order.column == "typeahead" {
            parts.push(format!("{alias}.lft ASC"));
            continue;
        }
        if order.column == "latest_activity_at" {
            let direction = if order.descending { "DESC" } else { "ASC" };
            parts.push(format!(
                "{} {direction}",
                project_latest_activity_sql(alias)
            ));
            continue;
        }
        let direction = if order.descending { "DESC" } else { "ASC" };
        parts.push(format!("{alias}.{} {direction}", order.column));
    }
    if !has_id {
        parts.push(format!("{alias}.id DESC"));
    }
    parts.join(", ")
}

fn project_shared_versions_scope_sql(project_ph: &str) -> String {
    format!(
        "(v.project_id = {project_ph} OR (v.sharing = 'system' AND p.active = true) OR (v.sharing = 'tree' AND p.active = true AND v.project_id IN (WITH RECURSIVE anc AS (SELECT id, parent_id FROM projects WHERE id = {project_ph} UNION ALL SELECT pr.id, pr.parent_id FROM projects pr JOIN anc a ON pr.id = a.parent_id), root AS (SELECT id FROM anc WHERE parent_id IS NULL), tree AS (SELECT id FROM root UNION ALL SELECT c.id FROM projects c JOIN tree t ON c.parent_id = t.id) SELECT id FROM tree)) OR (v.sharing IN ('hierarchy', 'descendants') AND p.active = true AND v.project_id IN (WITH RECURSIVE anc AS (SELECT id, parent_id FROM projects WHERE id = {project_ph} UNION ALL SELECT pr.id, pr.parent_id FROM projects pr JOIN anc a ON pr.id = a.parent_id) SELECT id FROM anc WHERE id <> {project_ph})) OR (v.sharing = 'hierarchy' AND p.active = true AND v.project_id IN (WITH RECURSIVE desc_tree AS (SELECT id FROM projects WHERE id = {project_ph} UNION ALL SELECT c.id FROM projects c JOIN desc_tree d ON c.parent_id = d.id) SELECT id FROM desc_tree)))"
    )
}

fn apply_version_filters_sql(
    alias: &str,
    filters: &VersionFilterSet,
    conditions: &mut Vec<String>,
    binds: &mut Vec<SqlBind>,
) {
    if let Some(filter) = &filters.status {
        match filter {
            VersionListFilter::Equals(values) => {
                if values.is_empty() {
                    conditions.push("1 = 0".to_string());
                } else {
                    let placeholders: Vec<String> = values
                        .iter()
                        .map(|value| next_ph(binds, SqlBind::Text(value.clone())))
                        .collect();
                    conditions.push(format!("{alias}.status IN ({})", placeholders.join(", ")));
                }
            }
            VersionListFilter::NotEquals(values) => {
                if !values.is_empty() {
                    let placeholders: Vec<String> = values
                        .iter()
                        .map(|value| next_ph(binds, SqlBind::Text(value.clone())))
                        .collect();
                    conditions.push(format!(
                        "{alias}.status NOT IN ({})",
                        placeholders.join(", ")
                    ));
                }
            }
        }
    }
    if let Some(filter) = &filters.sharing {
        match filter {
            VersionListFilter::Equals(values) => {
                if values.is_empty() {
                    conditions.push("1 = 0".to_string());
                } else {
                    let placeholders: Vec<String> = values
                        .iter()
                        .map(|value| next_ph(binds, SqlBind::Text(value.clone())))
                        .collect();
                    conditions.push(format!("{alias}.sharing IN ({})", placeholders.join(", ")));
                }
            }
            VersionListFilter::NotEquals(values) => {
                if !values.is_empty() {
                    let placeholders: Vec<String> = values
                        .iter()
                        .map(|value| next_ph(binds, SqlBind::Text(value.clone())))
                        .collect();
                    conditions.push(format!(
                        "{alias}.sharing NOT IN ({})",
                        placeholders.join(", ")
                    ));
                }
            }
        }
    }
    if let Some(filter) = &filters.name {
        match filter {
            VersionNameFilter::Equals(values) => {
                if values.is_empty() {
                    conditions.push("1 = 0".to_string());
                } else {
                    let placeholders: Vec<String> = values
                        .iter()
                        .map(|value| next_ph(binds, SqlBind::Text(value.to_lowercase())))
                        .collect();
                    conditions.push(format!(
                        "LOWER({alias}.name) IN ({})",
                        placeholders.join(", ")
                    ));
                }
            }
            VersionNameFilter::NotEquals(values) => {
                if !values.is_empty() {
                    let placeholders: Vec<String> = values
                        .iter()
                        .map(|value| next_ph(binds, SqlBind::Text(value.to_lowercase())))
                        .collect();
                    conditions.push(format!(
                        "LOWER({alias}.name) NOT IN ({})",
                        placeholders.join(", ")
                    ));
                }
            }
            VersionNameFilter::Contains(value) => {
                let pattern = format!("%{}%", value.to_lowercase());
                let ph = next_ph(binds, SqlBind::Text(pattern));
                conditions.push(format!("LOWER({alias}.name) LIKE {ph}"));
            }
            VersionNameFilter::NotContains(value) => {
                let pattern = format!("%{}%", value.to_lowercase());
                let ph = next_ph(binds, SqlBind::Text(pattern));
                conditions.push(format!("LOWER({alias}.name) NOT LIKE {ph}"));
            }
        }
    }
}

fn project_order_by_sql(
    orders: &[ListOrder],
    viewer: &UserRecord,
    binds: &mut Vec<SqlBind>,
) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(orders.len() + 1);
    let mut has_id = false;
    for order in orders {
        if order.column == "id" {
            has_id = true;
        }
        if order.column == "typeahead" {
            parts.push("p.lft ASC".to_string());
            continue;
        }
        if order.column == "latest_activity_at" {
            let direction = if order.descending { "DESC" } else { "ASC" };
            parts.push(format!("{} {direction}", project_latest_activity_sql("p")));
            continue;
        }
        if order.column == "required_disk_space" {
            let direction = if order.descending { "DESC" } else { "ASC" };
            let expression = "(COALESCE((SELECT SUM(a.filesize) FROM wikis wiki JOIN wiki_pages pages ON pages.wiki_id = wiki.id JOIN attachments a ON a.container_id = pages.id AND a.container_type = 'WikiPage' WHERE wiki.project_id = p.id), 0) + COALESCE((SELECT SUM(a.filesize) FROM work_packages wp JOIN attachments a ON a.container_id = wp.id AND a.container_type = 'WorkPackage' WHERE wp.project_id = p.id), 0) + COALESCE((SELECT SUM(repositories.required_storage_bytes) FROM repositories WHERE repositories.project_id = p.id), 0))";
            parts.push(format!("{expression} {direction}"));
            continue;
        }
        if order.column == "project_phase" {
            let direction = if order.descending { "DESC" } else { "ASC" };
            let definition_id = order.parameter.unwrap_or(0);
            let definition_ph = next_ph(binds, SqlBind::Int(definition_id));
            let permission =
                project_permission_visibility_clause(binds, viewer, "view_project_phases");
            let start_expr = format!(
                "(SELECT pp.start_date FROM project_phases pp WHERE pp.project_id = p.id AND pp.active = true AND pp.definition_id = {definition_ph} AND {permission} LIMIT 1)"
            );
            let finish_expr = format!(
                "(SELECT pp.finish_date FROM project_phases pp WHERE pp.project_id = p.id AND pp.active = true AND pp.definition_id = {definition_ph} AND {permission} LIMIT 1)"
            );
            parts.push(format!(
                "{start_expr} {direction}, {finish_expr} {direction}"
            ));
            continue;
        }
        let direction = if order.descending { "DESC" } else { "ASC" };
        parts.push(format!("p.{} {direction}", order.column));
    }
    if !has_id {
        parts.push("p.id DESC".to_string());
    }
    parts.join(", ")
}

fn query_list_filter_conditions(
    filters: &QueryListFilters,
    binds: &mut Vec<SqlBind>,
) -> Vec<String> {
    let mut conditions: Vec<String> = Vec::new();
    if let Some(filter) = &filters.project_id {
        match filter {
            QueryIntegerOptionalFilter::In(ids) | QueryIntegerOptionalFilter::NotIn(ids) => {
                let negated = matches!(filter, QueryIntegerOptionalFilter::NotIn(_));
                if ids.is_empty() {
                    conditions.push(if negated {
                        "1 = 1".to_string()
                    } else {
                        "1 = 0".to_string()
                    });
                } else {
                    let placeholders = int_in_clause_i64(ids, binds);
                    if negated {
                        conditions.push(format!(
                            "(q.project_id IS NULL OR q.project_id NOT IN ({placeholders}))"
                        ));
                    } else {
                        conditions.push(format!("q.project_id IN ({placeholders})"));
                    }
                }
            }
            QueryIntegerOptionalFilter::Any => {
                conditions.push("q.project_id IS NOT NULL".to_string());
            }
            QueryIntegerOptionalFilter::None => {
                conditions.push("q.project_id IS NULL".to_string());
            }
        }
    }
    if let Some(filter) = &filters.project_identifier {
        match filter {
            QueryIdentifierFilter::In(values) | QueryIdentifierFilter::NotIn(values) => {
                let negated = matches!(filter, QueryIdentifierFilter::NotIn(_));
                if values.is_empty() {
                    conditions.push(if negated {
                        "1 = 1".to_string()
                    } else {
                        "1 = 0".to_string()
                    });
                } else {
                    let placeholders = text_in_clause(values, binds);
                    if negated {
                        conditions.push(format!(
                            "(p.id IS NOT NULL AND p.identifier NOT IN ({placeholders}))"
                        ));
                    } else {
                        conditions.push(format!(
                            "(p.id IS NOT NULL AND p.identifier IN ({placeholders}))"
                        ));
                    }
                }
            }
        }
    }
    if let Some(from) = &filters.updated_at_from {
        let ph = next_ph(binds, SqlBind::Text(from.clone()));
        conditions.push(format!(
            "q.updated_at >= (({ph}::date)::timestamp AT TIME ZONE 'UTC')"
        ));
    }
    if let Some(to) = &filters.updated_at_to {
        let ph = next_ph(binds, SqlBind::Text(to.clone()));
        if filters.updated_at_to_end_of_day {
            conditions.push(format!(
                "q.updated_at <= ((({ph}::date)::timestamp AT TIME ZONE 'UTC') + INTERVAL '1 day')"
            ));
        } else {
            conditions.push(format!(
                "q.updated_at <= (({ph}::date)::timestamp AT TIME ZONE 'UTC')"
            ));
        }
    }
    if let Some(filter) = &filters.id {
        match filter {
            QueryIdFilter::In(ids) | QueryIdFilter::NotIn(ids) => {
                let negated = matches!(filter, QueryIdFilter::NotIn(_));
                if ids.is_empty() {
                    conditions.push(if negated {
                        "1 = 1".to_string()
                    } else {
                        "1 = 0".to_string()
                    });
                } else {
                    let placeholders = int_in_clause_i64(ids, binds);
                    if negated {
                        conditions.push(format!("(q.id IS NULL OR q.id NOT IN ({placeholders}))"));
                    } else {
                        conditions.push(format!("q.id IN ({placeholders})"));
                    }
                }
            }
            QueryIdFilter::GreaterOrEqual(value) => {
                let ph = next_ph(binds, SqlBind::Int(*value));
                conditions.push(format!("q.id >= {ph}"));
            }
            QueryIdFilter::LessOrEqual(value) => {
                let ph = next_ph(binds, SqlBind::Int(*value));
                conditions.push(format!("q.id <= {ph}"));
            }
            QueryIdFilter::Any => conditions.push("q.id IS NOT NULL".to_string()),
            QueryIdFilter::None => conditions.push("q.id IS NULL".to_string()),
        }
    }
    conditions
}

async fn fetch_all_bound(
    sql: &str,
    binds: &[SqlBind],
    pool: &PgPool,
) -> Result<Vec<sqlx::postgres::PgRow>, sqlx::Error> {
    let mut query = sqlx::query(sql);
    for bind in binds {
        query = match bind {
            SqlBind::Int(value) => query.bind(*value),
            SqlBind::Bool(value) => query.bind(*value),
            SqlBind::Text(value) => query.bind(value.clone()),
        };
    }
    query.fetch_all(pool).await
}

async fn fetch_optional_bound(
    sql: &str,
    binds: &[SqlBind],
    pool: &PgPool,
) -> Result<Option<sqlx::postgres::PgRow>, sqlx::Error> {
    let mut query = sqlx::query(sql);
    for bind in binds {
        query = match bind {
            SqlBind::Int(value) => query.bind(*value),
            SqlBind::Bool(value) => query.bind(*value),
            SqlBind::Text(value) => query.bind(value.clone()),
        };
    }
    query.fetch_optional(pool).await
}

async fn fetch_scalar_i64_bound(
    sql: &str,
    binds: &[SqlBind],
    pool: &PgPool,
) -> Result<i64, sqlx::Error> {
    let mut query = sqlx::query_scalar::<_, i64>(sql);
    for bind in binds {
        query = match bind {
            SqlBind::Int(value) => query.bind(*value),
            SqlBind::Bool(value) => query.bind(*value),
            SqlBind::Text(value) => query.bind(value.clone()),
        };
    }
    query.fetch_one(pool).await
}

const PROJECT_PERMISSION_NAMES: &[&str] = &[
    "view_project",
    "edit_project",
    "manage_members",
    "view_members",
    "manage_versions",
    "view_project_phases",
    "view_work_packages",
    "add_work_packages",
    "edit_work_packages",
    "move_work_packages",
    "copy_work_packages",
    "add_work_package_comments",
    "add_work_package_attachments",
    "manage_types",
    "manage_project_variants",
    "export_work_packages",
    "delete_work_packages",
    "manage_work_package_relations",
    "manage_subtasks",
    "view_work_package_watchers",
    "add_work_package_watchers",
    "delete_work_package_watchers",
    "assign_versions",
    "change_work_package_status",
    "view_file_links",
    "manage_file_links",
    "view_internal_comments",
    "edit_work_package_comments",
    "edit_own_work_package_comments",
    "edit_others_internal_comments",
    "edit_own_internal_comments",
    "view_news",
    "manage_news",
    "view_wiki_pages",
    "edit_wiki_pages",
    "view_changesets",
    "save_queries",
    "view_shared_work_packages",
    "manage_public_queries",
    "show_board_views",
    "manage_board_views",
];

fn permission_enabled_for_modules(permission: &str, modules: &[String]) -> bool {
    let has = |name: &str| modules.iter().any(|module| module == name);
    match permission {
        "view_work_packages"
        | "add_work_packages"
        | "edit_work_packages"
        | "move_work_packages"
        | "copy_work_packages"
        | "add_work_package_comments"
        | "add_work_package_attachments"
        | "manage_types"
        | "manage_project_variants"
        | "export_work_packages"
        | "delete_work_packages"
        | "manage_work_package_relations"
        | "manage_subtasks"
        | "view_work_package_watchers"
        | "add_work_package_watchers"
        | "delete_work_package_watchers"
        | "assign_versions"
        | "change_work_package_status"
        | "view_file_links"
        | "manage_file_links"
        | "view_internal_comments"
        | "edit_work_package_comments"
        | "edit_own_work_package_comments"
        | "edit_others_internal_comments"
        | "edit_own_internal_comments" => has("work_package_tracking"),
        "show_board_views" | "manage_board_views" => has("board_view"),
        "view_news" | "manage_news" => has("news"),
        "view_wiki_pages" | "edit_wiki_pages" => has("wiki"),
        "view_changesets" => has("repository"),
        _ => true,
    }
}

fn user_profile_from_row(row: &sqlx::postgres::PgRow) -> Result<UserProfile, RepoError> {
    Ok(UserProfile {
        id: row.try_get("id").map_err(repo_error)?,
        login: row.try_get("login").map_err(repo_error)?,
        admin: row.try_get("admin").map_err(repo_error)?,
        status: row.try_get("status").map_err(repo_error)?,
        language: row.try_get("language").map_err(repo_error)?,
        firstname: row.try_get("firstname").map_err(repo_error)?,
        lastname: row.try_get("lastname").map_err(repo_error)?,
        mail: row.try_get("mail").map_err(repo_error)?,
        identity_url: row.try_get("identity_url").map_err(repo_error)?,
        created_at: row.try_get("created_at_iso").map_err(repo_error)?,
        updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
    })
}

fn project_record_from_row(row: &sqlx::postgres::PgRow) -> Result<ProjectRecord, RepoError> {
    Ok(ProjectRecord {
        id: row.try_get("id").map_err(repo_error)?,
        identifier: row.try_get("identifier").map_err(repo_error)?,
        name: row.try_get("name").map_err(repo_error)?,
        active: row.try_get("active").map_err(repo_error)?,
        public: row.try_get("public").map_err(repo_error)?,
        description: row.try_get("description").map_err(repo_error)?,
        status_explanation: row.try_get("status_explanation").map_err(repo_error)?,
        status_code: row.try_get("status_code").map_err(repo_error)?,
        parent_id: row.try_get("parent_id").map_err(repo_error)?,
        created_at: row.try_get("created_at_iso").map_err(repo_error)?,
        updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
        favorited: row.try_get("favorited").map_err(repo_error)?,
    })
}

fn user_from_row(row: &sqlx::postgres::PgRow) -> Result<UserRecord, RepoError> {
    let user_type: Option<String> = row.try_get("user_type").map_err(repo_error)?;
    Ok(UserRecord {
        id: row.try_get("id").map_err(repo_error)?,
        login: row.try_get("login").map_err(repo_error)?,
        user_type,
        admin: row.try_get("admin").map_err(repo_error)?,
        status: row.try_get("status").map_err(repo_error)?,
        language: row.try_get("language").map_err(repo_error)?,
    })
}

async fn fetch_user(
    pool: &PgPool,
    sql: &str,
    bind_login: Option<&str>,
) -> Result<Option<UserRecord>, RepoError> {
    let mut query = sqlx::query(sql);
    if let Some(login) = bind_login {
        query = query.bind(login);
    }
    let row = query.fetch_optional(pool).await.map_err(repo_error)?;
    row.as_ref().map(user_from_row).transpose()
}

fn unquote_setting(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 {
        let bytes = trimmed.as_bytes();
        if (bytes[0] == b'\'' && bytes[trimmed.len() - 1] == b'\'')
            || (bytes[0] == b'"' && bytes[trimmed.len() - 1] == b'"')
        {
            return trimmed[1..trimmed.len() - 1].to_string();
        }
    }
    trimmed.to_string()
}

fn parse_bool_setting(value: Option<&str>) -> bool {
    value
        .map(|raw| raw.trim().eq_ignore_ascii_case("true") || raw.trim() == "1")
        .unwrap_or(false)
}

#[async_trait]
impl AuthRepository for PgStatusRepository {
    async fn auth_settings(&self) -> Result<AuthSettings, RepoError> {
        let rows = sqlx::query(
            "SELECT name, value FROM settings WHERE name IN ( \
                'api_tokens_enabled', 'hashed_token_pepper', 'session_cookie_name', \
                'session_ttl_enabled', 'session_ttl')",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        let mut settings = std::collections::HashMap::new();
        for row in rows {
            let name: String = row.try_get("name").map_err(repo_error)?;
            let value: Option<String> = row.try_get("value").map_err(repo_error)?;
            if let Some(value) = value {
                settings.insert(name, unquote_setting(&value));
            }
        }
        let session_cookie_name = settings
            .get("session_cookie_name")
            .filter(|value| !value.is_empty())
            .cloned()
            .unwrap_or_else(|| "_open_project_session".to_string());
        let session_ttl_minutes = settings
            .get("session_ttl")
            .and_then(|value| value.trim().parse::<i64>().ok())
            .unwrap_or(0);
        Ok(AuthSettings {
            api_tokens_enabled: parse_bool_setting(
                settings.get("api_tokens_enabled").map(String::as_str),
            ),
            hashed_token_pepper: settings.get("hashed_token_pepper").cloned(),
            session_cookie_name,
            session_ttl_enabled: parse_bool_setting(
                settings.get("session_ttl_enabled").map(String::as_str),
            ),
            session_ttl_minutes,
        })
    }

    async fn find_session(&self, session_id: &str) -> Result<Option<SessionRecord>, RepoError> {
        let sql = "SELECT s.user_id AS session_user_id, \
                extract(epoch from s.updated_at)::bigint AS updated_epoch, \
                u.id, u.login, u.\"type\" AS user_type, u.admin, u.status, u.language \
            FROM sessions s \
            LEFT JOIN users u ON u.id = s.user_id AND u.\"type\" = 'User' \
            WHERE s.session_id = $1 \
            LIMIT 1";
        let row = sqlx::query(sql)
            .bind(session_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        match row {
            None => Ok(None),
            Some(row) => {
                let user_id: Option<i64> = row.try_get("session_user_id").map_err(repo_error)?;
                let updated_at_epoch: Option<i64> =
                    row.try_get("updated_epoch").map_err(repo_error)?;
                let joined_user_id: Option<i64> = row.try_get("id").map_err(repo_error)?;
                let user = if joined_user_id.is_some() {
                    Some(user_from_row(&row)?)
                } else {
                    None
                };
                Ok(Some(SessionRecord {
                    user_id,
                    updated_at_epoch,
                    user,
                }))
            }
        }
    }

    async fn find_password_user(&self, login: &str) -> Result<Option<PasswordUser>, RepoError> {
        let sql = "SELECT u.id, u.login, u.\"type\" AS user_type, u.admin, u.status, u.language, \
                u.force_password_change, p.hashed_password \
            FROM users u JOIN user_passwords p ON p.user_id = u.id \
            WHERE lower(u.login) = lower($1) AND u.\"type\" = 'User' AND u.status <> 5 \
            ORDER BY p.id DESC LIMIT 1";
        let row = sqlx::query(sql)
            .bind(login)
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        match row {
            None => Ok(None),
            Some(row) => {
                let password_hash: String = row.try_get("hashed_password").map_err(repo_error)?;
                let force_password_change: Option<bool> =
                    row.try_get("force_password_change").map_err(repo_error)?;
                Ok(Some(PasswordUser {
                    user: user_from_row(&row)?,
                    password_hash,
                    force_password_change: force_password_change.unwrap_or(false),
                }))
            }
        }
    }

    async fn create_session(
        &self,
        session_id: &str,
        user_id: i64,
        data: &str,
    ) -> Result<(), RepoError> {
        sqlx::query(
            "INSERT INTO sessions (session_id, data, user_id, updated_at) \
             VALUES ($1, $2, $3, (now() at time zone 'utc'))",
        )
        .bind(session_id)
        .bind(data)
        .bind(user_id)
        .execute(&self.pool)
        .await
        .map_err(repo_error)?;
        Ok(())
    }

    async fn delete_session(&self, session_id: &str) -> Result<(), RepoError> {
        sqlx::query("DELETE FROM sessions WHERE session_id = $1")
            .bind(session_id)
            .execute(&self.pool)
            .await
            .map_err(repo_error)?;
        Ok(())
    }

    async fn find_token_user(
        &self,
        modern_hash: &str,
        legacy_hash: Option<&str>,
    ) -> Result<TokenLookup, RepoError> {
        let sql = "SELECT t.id AS token_id, u.id, u.login, u.\"type\" AS user_type, \
                u.admin, u.status, u.language \
            FROM tokens t LEFT JOIN users u ON u.id = t.user_id AND u.\"type\" = 'User' \
            WHERE t.type = 'Token::API' \
              AND (t.value = $1 OR ($2::text IS NOT NULL AND t.value = $2)) \
              AND (t.expires_on IS NULL OR t.expires_on >= now()) \
            ORDER BY t.id LIMIT 1";
        let row = sqlx::query(sql)
            .bind(modern_hash)
            .bind(legacy_hash)
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        match row {
            None => Ok(TokenLookup::NotFound),
            Some(row) => {
                let user_id: Option<i64> = row.try_get("id").map_err(repo_error)?;
                if user_id.is_none() {
                    Ok(TokenLookup::UserRow(None))
                } else {
                    Ok(TokenLookup::UserRow(Some(user_from_row(&row)?)))
                }
            }
        }
    }
}

fn type_from_row(row: &sqlx::postgres::PgRow) -> Result<TypeView, RepoError> {
    Ok(TypeView {
        id: row.try_get("id").map_err(repo_error)?,
        name: row.try_get("name").map_err(repo_error)?,
        description: row.try_get("description").map_err(repo_error)?,
        color: row.try_get("color_hexcode").map_err(repo_error)?,
        position: row.try_get("position").map_err(repo_error)?,
        is_default: row.try_get("is_default").map_err(repo_error)?,
        is_milestone: row.try_get("is_milestone").map_err(repo_error)?,
        created_at: row.try_get("created_at_iso").map_err(repo_error)?,
        updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
    })
}

fn priority_from_row(row: &sqlx::postgres::PgRow) -> Result<PriorityView, RepoError> {
    Ok(PriorityView {
        id: row.try_get("id").map_err(repo_error)?,
        name: row.try_get("name").map_err(repo_error)?,
        position: row.try_get("position").map_err(repo_error)?,
        color: row.try_get("color_hexcode").map_err(repo_error)?,
        is_default: row.try_get("is_default").map_err(repo_error)?,
        is_active: row.try_get("active").map_err(repo_error)?,
    })
}

fn status_from_row(row: &sqlx::postgres::PgRow) -> Result<StatusRecord, RepoError> {
    Ok(StatusRecord {
        id: row.try_get("id").map_err(repo_error)?,
        name: row.try_get("name").map_err(repo_error)?,
        category: row.try_get("category").map_err(repo_error)?,
        is_default: row.try_get("is_default").map_err(repo_error)?,
        position: row.try_get("position").map_err(repo_error)?,
        default_done_ratio: row.try_get("default_done_ratio").map_err(repo_error)?,
        color_hexcode: row.try_get("color_hexcode").map_err(repo_error)?,
        is_readonly: row.try_get("is_readonly").map_err(repo_error)?,
        excluded_from_totals: row.try_get("excluded_from_totals").map_err(repo_error)?,
    })
}

const STATUS_SELECT: &str = "SELECT s.id, s.name, s.category, s.is_default, s.position, \
    s.default_done_ratio, c.hexcode AS color_hexcode, s.is_readonly, s.excluded_from_totals \
    FROM statuses s LEFT JOIN colors c ON c.id = s.color_id";

fn meeting_visibility_clause(viewer: &UserRecord, binds: &mut Vec<SqlBind>) -> String {
    let uid_ph = next_ph(binds, SqlBind::Int(viewer.id));
    let admin_ph = next_ph(binds, SqlBind::Bool(viewer.active_admin()));
    let anon_ph = next_ph(binds, SqlBind::Bool(viewer.is_anonymous()));
    format!(
        "(p.active = true AND EXISTS (SELECT 1 FROM enabled_modules em WHERE em.project_id = p.id AND em.name = 'meetings') AND ({admin_ph}::boolean OR ({anon_ph}::boolean AND p.public = true AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_meetings' WHERE r.builtin = 2)) OR (NOT {admin_ph}::boolean AND NOT {anon_ph}::boolean AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id WHERE m.user_id = {uid_ph} AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL AND rp.permission = 'view_meetings') OR (p.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = {uid_ph} AND m2.project_id = p.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_meetings' WHERE r.builtin = 1))))))"
    )
}

fn apply_meeting_participant_filter(
    kind: &str,
    filter: &MeetingParticipantFilter,
    conditions: &mut Vec<String>,
    binds: &mut Vec<SqlBind>,
) {
    match filter {
        MeetingParticipantFilter::In(ids) => {
            if ids.is_empty() {
                conditions.push("1 = 0".to_string());
            } else {
                let placeholders = int_in_clause_i64(ids, binds);
                conditions.push(format!(
                    "EXISTS (SELECT 1 FROM meeting_participants mp WHERE mp.meeting_id = m.id AND mp.user_id IN ({placeholders}) AND mp.{kind})"
                ));
            }
        }
        MeetingParticipantFilter::NotFirst(user_id) => {
            let ph = next_ph(binds, SqlBind::Int(*user_id));
            conditions.push(format!(
                "NOT EXISTS (SELECT 1 FROM meeting_participants mp WHERE mp.meeting_id = m.id AND mp.user_id = {ph} AND mp.{kind})"
            ));
        }
        MeetingParticipantFilter::Any => {
            conditions.push(format!(
                "EXISTS (SELECT 1 FROM meeting_participants mp WHERE mp.meeting_id = m.id AND mp.user_id IS NOT NULL AND mp.{kind})"
            ));
        }
        MeetingParticipantFilter::None => {
            conditions.push(format!(
                "NOT EXISTS (SELECT 1 FROM meeting_participants mp WHERE mp.meeting_id = m.id AND mp.{kind})"
            ));
        }
    }
}

fn meeting_record_from_row(row: &sqlx::postgres::PgRow) -> Result<MeetingRecord, RepoError> {
    Ok(MeetingRecord {
        id: row.try_get("id").map_err(repo_error)?,
        project_id: row.try_get("project_id").map_err(repo_error)?,
        project_name: row.try_get("project_name").map_err(repo_error)?,
        title: row.try_get("title").map_err(repo_error)?,
        location: row.try_get("location").map_err(repo_error)?,
        lock_version: row.try_get("lock_version").map_err(repo_error)?,
        start_time: row.try_get("start_time_iso").map_err(repo_error)?,
        end_time: row.try_get("end_time_iso").map_err(repo_error)?,
        duration: row.try_get("duration").map_err(repo_error)?,
        state: row.try_get("state").map_err(repo_error)?,
        agenda_sorting_mode: row.try_get("agenda_sorting_mode").map_err(repo_error)?,
        sharing: row.try_get("sharing").map_err(repo_error)?,
        template: row.try_get("template").map_err(repo_error)?,
        notify: row.try_get("notify").map_err(repo_error)?,
        author_id: row.try_get("author_id").map_err(repo_error)?,
        recurring_meeting_id: row.try_get("recurring_meeting_id").map_err(repo_error)?,
        created_at: row.try_get("created_at_iso").map_err(repo_error)?,
        updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
    })
}

const MEETING_SELECT_COLUMNS: &str = "SELECT m.id, m.project_id, p.name AS project_name, m.title, m.location, m.lock_version, to_char(m.start_time AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS start_time_iso, to_char((m.start_time + (m.duration * interval '1 hour')) AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS end_time_iso, m.duration, m.state, m.agenda_sorting_mode, m.sharing, m.template, m.notify, m.author_id, m.recurring_meeting_id, to_char(m.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(m.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM meetings m JOIN projects p ON p.id = m.project_id";

fn meeting_section_record_from_row(
    row: &sqlx::postgres::PgRow,
) -> Result<MeetingSectionRecord, RepoError> {
    Ok(MeetingSectionRecord {
        id: row.try_get("id").map_err(repo_error)?,
        meeting_id: row.try_get("meeting_id").map_err(repo_error)?,
        meeting_title: row.try_get("meeting_title").map_err(repo_error)?,
        meeting_recurring: row.try_get("meeting_recurring").map_err(repo_error)?,
        title: row.try_get("title").map_err(repo_error)?,
        position: row.try_get("position").map_err(repo_error)?,
        backlog: row.try_get("backlog").map_err(repo_error)?,
        created_at: row.try_get("created_at_iso").map_err(repo_error)?,
        updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
    })
}

fn meeting_agenda_item_record_from_row(
    row: &sqlx::postgres::PgRow,
) -> Result<MeetingAgendaItemRecord, RepoError> {
    Ok(MeetingAgendaItemRecord {
        id: row.try_get("id").map_err(repo_error)?,
        meeting_id: row.try_get("meeting_id").map_err(repo_error)?,
        meeting_section_id: row.try_get("meeting_section_id").map_err(repo_error)?,
        author_id: row.try_get("author_id").map_err(repo_error)?,
        presenter_id: row.try_get("presenter_id").map_err(repo_error)?,
        work_package_id: row.try_get("work_package_id").map_err(repo_error)?,
        title: row.try_get("title").map_err(repo_error)?,
        notes: row.try_get("notes").map_err(repo_error)?,
        position: row.try_get("position").map_err(repo_error)?,
        duration_in_minutes: row.try_get("duration_in_minutes").map_err(repo_error)?,
        item_type: row.try_get("item_type").map_err(repo_error)?,
        lock_version: row.try_get("lock_version").map_err(repo_error)?,
        created_at: row.try_get("created_at_iso").map_err(repo_error)?,
        updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
        vote_score: row.try_get("vote_score").map_err(repo_error)?,
    })
}

fn meeting_outcome_record_from_row(
    row: &sqlx::postgres::PgRow,
) -> Result<MeetingOutcomeRecord, RepoError> {
    Ok(MeetingOutcomeRecord {
        id: row.try_get("id").map_err(repo_error)?,
        kind: row.try_get("kind").map_err(repo_error)?,
        notes: row.try_get("notes").map_err(repo_error)?,
        meeting_agenda_item_id: row.try_get("meeting_agenda_item_id").map_err(repo_error)?,
        agenda_item_title: row.try_get("agenda_item_title").map_err(repo_error)?,
        work_package_id: row.try_get("work_package_id").map_err(repo_error)?,
        author_id: row.try_get("author_id").map_err(repo_error)?,
        created_at: row.try_get("created_at_iso").map_err(repo_error)?,
        updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
    })
}

const MEETING_SECTION_SELECT: &str = r#"SELECT s.id, s.meeting_id, COALESCE(ml.title, '') AS meeting_title, (ml.recurring_meeting_id IS NOT NULL) AS meeting_recurring, s.title, s.position, s.backlog, to_char(s.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at_iso, to_char(s.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS updated_at_iso FROM meeting_sections s JOIN meetings ml ON ml.id = s.meeting_id"#;

const MEETING_AGENDA_ITEM_SELECT: &str = r#"SELECT ai.id, ai.meeting_id, ai.meeting_section_id, ai.author_id, ai.presenter_id, ai.work_package_id, ai.title, ai.notes, ai.position, ai.duration_in_minutes, ai.item_type, ai.lock_version, to_char(ai.created_at, 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at_iso, to_char(ai.updated_at, 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS updated_at_iso, (SELECT COALESCE(SUM(CASE er.reaction WHEN 'thumbs_up' THEN 1 WHEN 'thumbs_down' THEN -1 ELSE 0 END), 0) FROM emoji_reactions er WHERE er.reactable_type = 'MeetingAgendaItem' AND er.reactable_id = ai.id) AS vote_score FROM meeting_agenda_items ai"#;

const MEETING_OUTCOME_SELECT: &str = r#"SELECT o.id, o.kind, o.notes, o.meeting_agenda_item_id, ai.title AS agenda_item_title, o.work_package_id, o.author_id, to_char(o.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at_iso, to_char(o.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS updated_at_iso FROM meeting_outcomes o LEFT JOIN meeting_agenda_items ai ON ai.id = o.meeting_agenda_item_id"#;

fn recurring_meeting_record_from_row(
    row: &sqlx::postgres::PgRow,
) -> Result<RecurringMeetingRecord, RepoError> {
    Ok(RecurringMeetingRecord {
        id: row.try_get("id").map_err(repo_error)?,
        title: row.try_get("title").map_err(repo_error)?,
        frequency: row.try_get("frequency").map_err(repo_error)?,
        monthly_day: row.try_get("monthly_day").map_err(repo_error)?,
        monthly_ordinal: row.try_get("monthly_ordinal").map_err(repo_error)?,
        monthly_weekday: row.try_get("monthly_weekday").map_err(repo_error)?,
        interval: row.try_get("interval").map_err(repo_error)?,
        end_after: row.try_get("end_after").map_err(repo_error)?,
        end_date: row.try_get("end_date_iso").map_err(repo_error)?,
        iterations: row.try_get("iterations").map_err(repo_error)?,
        time_zone: row.try_get("time_zone").map_err(repo_error)?,
        start_time: row.try_get("start_time_iso").map_err(repo_error)?,
        location: row.try_get("location").map_err(repo_error)?,
        duration: row.try_get("duration").map_err(repo_error)?,
        notify: row.try_get("notify").map_err(repo_error)?,
        project_id: row.try_get("project_id").map_err(repo_error)?,
        author_id: row.try_get("author_id").map_err(repo_error)?,
        template_id: row.try_get("template_id").map_err(repo_error)?,
        template_title: row.try_get("template_title").map_err(repo_error)?,
        created_at: row.try_get("created_at_iso").map_err(repo_error)?,
        updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
    })
}

const RECURRING_MEETING_SELECT: &str = r#"SELECT rm.id, COALESCE(rm.title, '') AS title, rm.frequency, rm.monthly_day, rm.monthly_ordinal, rm.monthly_weekday, rm.interval, rm.end_after, to_char(rm.end_date, 'YYYY-MM-DD') AS end_date_iso, rm.iterations, rm.time_zone, to_char(rm.start_time AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS start_time_iso, tmpl.location AS location, tmpl.duration AS duration, tmpl.notify AS notify, tmpl.id AS template_id, tmpl.title AS template_title, rm.project_id, rm.author_id, to_char(rm.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at_iso, to_char(rm.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS updated_at_iso FROM recurring_meetings rm JOIN projects p ON p.id = rm.project_id LEFT JOIN LATERAL (SELECT m.id, m.title, m.location, m.duration, m.notify FROM meetings m WHERE m.recurring_meeting_id = rm.id AND m.template = true ORDER BY m.id ASC LIMIT 1) tmpl ON true"#;

fn token_like_clauses(column: &str, value: &str, binds: &mut Vec<SqlBind>) -> Vec<String> {
    value
        .split_whitespace()
        .map(|token| {
            let pattern = format!("%{}%", escape_like_term(token));
            let ph = next_ph(binds, SqlBind::Text(pattern));
            format!("{column} ILIKE {ph}")
        })
        .collect()
}

fn push_relation_filter_condition(
    conditions: &mut Vec<String>,
    binds: &mut Vec<SqlBind>,
    filter: &RelationFilterCondition,
) {
    if filter.ids.is_empty() {
        return;
    }
    let placeholders: Vec<String> = filter
        .ids
        .iter()
        .map(|id| next_ph(binds, SqlBind::Int(*id)))
        .collect();
    let in_list = placeholders.join(", ");
    if matches!(filter.kind, RelationFilterKind::Relates) {
        let from_to = format!(
            "SELECT to_id FROM relations WHERE relation_type = 'relates' AND from_id IN ({in_list})"
        );
        let to_from = format!(
            "SELECT from_id FROM relations WHERE relation_type = 'relates' AND to_id IN ({in_list})"
        );
        if filter.negated {
            conditions.push(format!(
                "wp.id NOT IN ({from_to}) AND wp.id NOT IN ({to_from})"
            ));
        } else {
            conditions.push(format!("(wp.id IN ({from_to}) OR wp.id IN ({to_from}))"));
        }
        return;
    }
    let (relation_type, match_column, select_column) = match filter.kind {
        RelationFilterKind::Precedes => ("follows", "from_id", "to_id"),
        RelationFilterKind::Follows => ("follows", "to_id", "from_id"),
        RelationFilterKind::Duplicates => ("duplicates", "to_id", "from_id"),
        RelationFilterKind::Duplicated => ("duplicates", "from_id", "to_id"),
        RelationFilterKind::Blocks => ("blocks", "to_id", "from_id"),
        RelationFilterKind::Blocked => ("blocks", "from_id", "to_id"),
        RelationFilterKind::Partof => ("includes", "from_id", "to_id"),
        RelationFilterKind::Includes => ("includes", "to_id", "from_id"),
        RelationFilterKind::Requires => ("requires", "to_id", "from_id"),
        RelationFilterKind::Required => ("requires", "from_id", "to_id"),
        RelationFilterKind::Relates => return,
    };
    let subquery = format!(
        "SELECT {select_column} FROM relations WHERE relation_type = '{relation_type}' AND {match_column} IN ({in_list})"
    );
    if filter.negated {
        conditions.push(format!("wp.id NOT IN ({subquery})"));
    } else {
        conditions.push(format!("wp.id IN ({subquery})"));
    }
}

#[allow(clippy::too_many_arguments)]
fn push_version_condition(
    conditions: &mut Vec<String>,
    binds: &mut Vec<SqlBind>,
    kind: &str,
    in_ids: &[i64],
    not_ids: &[i64],
    any: bool,
    none: bool,
    status: Option<&str>,
) {
    if !in_ids.is_empty() {
        let placeholders: Vec<String> = in_ids
            .iter()
            .map(|id| next_ph(binds, SqlBind::Int(*id)))
            .collect();
        conditions.push(format!(
            "EXISTS (SELECT 1 FROM work_package_versions wpv WHERE wpv.work_package_id = wp.id AND wpv.kind = '{kind}' AND wpv.version_id IN ({}))",
            placeholders.join(", ")
        ));
    }
    if !not_ids.is_empty() {
        let placeholders: Vec<String> = not_ids
            .iter()
            .map(|id| next_ph(binds, SqlBind::Int(*id)))
            .collect();
        conditions.push(format!(
            "NOT EXISTS (SELECT 1 FROM work_package_versions wpv WHERE wpv.work_package_id = wp.id AND wpv.kind = '{kind}' AND wpv.version_id IN ({}))",
            placeholders.join(", ")
        ));
    }
    if any {
        conditions.push(format!(
            "EXISTS (SELECT 1 FROM work_package_versions wpv WHERE wpv.work_package_id = wp.id AND wpv.kind = '{kind}')"
        ));
    }
    if none {
        conditions.push(format!(
            "NOT EXISTS (SELECT 1 FROM work_package_versions wpv WHERE wpv.work_package_id = wp.id AND wpv.kind = '{kind}')"
        ));
    }
    if let Some(status) = status {
        let ph = next_ph(binds, SqlBind::Text(status.to_string()));
        conditions.push(format!(
            "EXISTS (SELECT 1 FROM work_package_versions wpv JOIN versions v ON v.id = wpv.version_id WHERE wpv.work_package_id = wp.id AND wpv.kind = '{kind}' AND v.status = {ph})"
        ));
    }
}

fn push_numeric_condition(
    conditions: &mut Vec<String>,
    binds: &mut Vec<SqlBind>,
    column: &str,
    condition: &Option<NumericFilterCondition>,
) {
    let Some(condition) = condition else {
        return;
    };
    match condition {
        NumericFilterCondition::In(values) => {
            let placeholders: Vec<String> = values
                .iter()
                .map(|value| format!("{}::float8", next_ph(binds, SqlBind::Int(*value))))
                .collect();
            conditions.push(format!("{column} IN ({})", placeholders.join(", ")));
        }
        NumericFilterCondition::NotIn(values) => {
            let placeholders: Vec<String> = values
                .iter()
                .map(|value| format!("{}::float8", next_ph(binds, SqlBind::Int(*value))))
                .collect();
            conditions.push(format!(
                "({column} IS NULL OR {column} NOT IN ({}))",
                placeholders.join(", ")
            ));
        }
        NumericFilterCondition::GreaterOrEqual(value) => {
            let ph = format!("{}::float8", next_ph(binds, SqlBind::Int(*value)));
            conditions.push(format!("{column} >= {ph}"));
        }
        NumericFilterCondition::LessOrEqual(value) => {
            let ph = format!("{}::float8", next_ph(binds, SqlBind::Int(*value)));
            conditions.push(format!("{column} <= {ph}"));
        }
        NumericFilterCondition::Any => conditions.push(format!("{column} IS NOT NULL")),
        NumericFilterCondition::None => conditions.push(format!("{column} IS NULL")),
    }
}

#[allow(clippy::too_many_arguments)]
fn push_nullable_id_conditions(
    conditions: &mut Vec<String>,
    binds: &mut Vec<SqlBind>,
    column: &str,
    in_ids: &[i64],
    in_null: bool,
    not_ids: &[i64],
    any: bool,
    none: bool,
) {
    if !in_ids.is_empty() {
        let placeholders: Vec<String> = in_ids
            .iter()
            .map(|id| next_ph(binds, SqlBind::Int(*id)))
            .collect();
        if in_null {
            conditions.push(format!(
                "({column} IS NULL OR {column} IN ({}))",
                placeholders.join(", ")
            ));
        } else {
            conditions.push(format!("{column} IN ({})", placeholders.join(", ")));
        }
    } else if in_null {
        conditions.push(format!("{column} IS NULL"));
    }
    if !not_ids.is_empty() {
        let placeholders: Vec<String> = not_ids
            .iter()
            .map(|id| next_ph(binds, SqlBind::Int(*id)))
            .collect();
        conditions.push(format!(
            "({column} IS NULL OR {column} NOT IN ({}))",
            placeholders.join(", ")
        ));
    }
    if any {
        conditions.push(format!("{column} IS NOT NULL"));
    }
    if none {
        conditions.push(format!("{column} IS NULL"));
    }
}

impl PgStatusRepository {
    async fn resolved_backlog_section(
        &self,
        meeting: &MeetingRecord,
    ) -> Result<Option<MeetingSectionRecord>, RepoError> {
        let backlog_meeting_id = if meeting.recurring_meeting_id.is_some() && !meeting.template {
            let Some(recurring_id) = meeting.recurring_meeting_id else {
                return Ok(None);
            };
            let template_id = sqlx::query_scalar::<_, i64>(
                "SELECT id FROM meetings WHERE recurring_meeting_id = $1 AND template = true ORDER BY id ASC LIMIT 1",
            )
            .bind(recurring_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
            match template_id {
                Some(id) => id,
                None => return Ok(None),
            }
        } else {
            meeting.id
        };
        let sql = format!(
            "{MEETING_SECTION_SELECT} WHERE s.meeting_id = $1 AND s.backlog = true ORDER BY s.position ASC, s.id ASC LIMIT 1"
        );
        let rows = fetch_all_bound(&sql, &[SqlBind::Int(backlog_meeting_id)], &self.pool)
            .await
            .map_err(repo_error)?;
        match rows.first() {
            Some(row) => Ok(Some(meeting_section_record_from_row(row)?)),
            None => Ok(None),
        }
    }
}

#[async_trait]
impl StatusRepository for PgStatusRepository {
    async fn anonymous_user(&self) -> Result<Option<UserRecord>, RepoError> {
        fetch_user(
            &self.pool,
            "SELECT id, login, \"type\" AS user_type, admin, status, language FROM users \
             WHERE \"type\" = 'AnonymousUser' ORDER BY id LIMIT 1",
            None,
        )
        .await
    }

    async fn find_user_by_login(&self, login: &str) -> Result<Option<UserRecord>, RepoError> {
        fetch_user(
            &self.pool,
            "SELECT id, login, \"type\" AS user_type, admin, status, language FROM users \
             WHERE login = $1 AND \"type\" = 'User' AND status <> 5 ORDER BY id LIMIT 1",
            Some(login),
        )
        .await
    }

    async fn user_has_view_work_packages_in_any_project(
        &self,
        user: &UserRecord,
    ) -> Result<bool, RepoError> {
        if !user.authorizable() {
            return Ok(false);
        }
        let sql = if user.active_admin() {
            "SELECT EXISTS ( \
                SELECT 1 FROM projects p \
                JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' \
                WHERE p.active = true \
             )"
        } else if user.is_anonymous() {
            "SELECT EXISTS ( \
                SELECT 1 FROM projects p \
                JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' \
                JOIN roles r ON r.builtin = 2 \
                JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_work_packages' \
                WHERE p.active = true AND p.public = true \
             )"
        } else {
            "SELECT EXISTS ( \
                SELECT 1 FROM projects p \
                JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' \
                WHERE p.active = true AND ( \
                    EXISTS ( \
                        SELECT 1 FROM members m \
                        JOIN member_roles mr ON mr.member_id = m.id \
                        JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission = 'view_work_packages' \
                        WHERE m.user_id = $1 AND m.project_id = p.id \
                          AND m.entity_type IS NULL AND m.entity_id IS NULL \
                    ) \
                    OR ( \
                        p.public = true \
                        AND NOT EXISTS ( \
                            SELECT 1 FROM members m2 \
                            WHERE m2.user_id = $1 AND m2.project_id = p.id \
                              AND m2.entity_type IS NULL AND m2.entity_id IS NULL \
                        ) \
                        AND EXISTS ( \
                            SELECT 1 FROM roles r \
                            JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_work_packages' \
                            WHERE r.builtin = 1 \
                        ) \
                    ) \
                ) \
             )"
        };
        let mut query = sqlx::query_scalar::<_, bool>(sql);
        if !user.active_admin() && !user.is_anonymous() {
            query = query.bind(user.id);
        }
        query.fetch_one(&self.pool).await.map_err(repo_error)
    }

    async fn user_has_view_work_package(&self, user: &UserRecord) -> Result<bool, RepoError> {
        if !user.authorizable() {
            return Ok(false);
        }
        // UserPermissibleService#allowed_in_any_project_scoped_entity?:
        // allowed_in_any_project? || entity_class.allowed_to(user, permissions).exists?
        if self
            .user_has_view_work_packages_in_any_project(user)
            .await?
        {
            return Ok(true);
        }
        let sql = if user.active_admin() {
            "SELECT EXISTS ( \
                SELECT 1 FROM work_packages wp \
                JOIN projects p ON p.id = wp.project_id AND p.active = true \
                JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' \
             )"
        } else if user.is_anonymous() {
            "SELECT EXISTS ( \
                SELECT 1 FROM work_packages wp WHERE wp.project_id IN ( \
                    SELECT p.id FROM projects p \
                    JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' \
                    JOIN roles r ON r.builtin = 2 \
                    JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_work_packages' \
                    WHERE p.active = true AND p.public = true \
                ) \
             )"
        } else {
            "SELECT EXISTS ( \
                SELECT 1 FROM work_packages wp WHERE \
                    wp.project_id IN ( \
                        SELECT m.project_id FROM members m \
                        JOIN projects p ON p.id = m.project_id AND p.active = true \
                        JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' \
                        JOIN member_roles mr ON mr.member_id = m.id \
                        JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission = 'view_work_packages' \
                        WHERE m.user_id = $1 AND m.entity_type IS NULL AND m.entity_id IS NULL \
                    ) \
                    OR wp.id IN ( \
                        SELECT m.entity_id FROM members m \
                        JOIN projects p ON p.id = m.project_id AND p.active = true \
                        JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' \
                        JOIN member_roles mr ON mr.member_id = m.id \
                        JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission = 'view_work_packages' \
                        WHERE m.user_id = $1 AND m.entity_type = 'WorkPackage' AND m.entity_id IS NOT NULL \
                    ) \
                    OR wp.project_id IN ( \
                        SELECT p.id FROM projects p \
                        JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' \
                        WHERE p.active = true AND p.public = true \
                        AND NOT EXISTS ( \
                            SELECT 1 FROM members m2 \
                            WHERE m2.user_id = $1 AND m2.project_id = p.id \
                              AND m2.entity_type IS NULL AND m2.entity_id IS NULL \
                        ) \
                        AND EXISTS ( \
                            SELECT 1 FROM roles r \
                            JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_work_packages' \
                            WHERE r.builtin = 1 \
                        ) \
                    ) \
             )"
        };
        let mut query = sqlx::query_scalar::<_, bool>(sql);
        if !user.active_admin() && !user.is_anonymous() {
            query = query.bind(user.id);
        }
        query.fetch_one(&self.pool).await.map_err(repo_error)
    }

    async fn list_statuses(&self) -> Result<Vec<StatusRecord>, RepoError> {
        let sql = format!("{STATUS_SELECT} ORDER BY s.position ASC NULLS LAST");
        let rows = sqlx::query(&sql)
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?;
        rows.iter().map(status_from_row).collect()
    }

    async fn find_status(&self, id: i64) -> Result<Option<StatusRecord>, RepoError> {
        let sql = format!("{STATUS_SELECT} WHERE s.id = $1");
        let row = sqlx::query(&sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        row.as_ref().map(status_from_row).transpose()
    }

    async fn instance_settings(&self) -> Result<InstanceSettings, RepoError> {
        let rows = sqlx::query(
            "SELECT name, value FROM settings WHERE name IN ('app_title', 'user_format')",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        let mut map = std::collections::HashMap::new();
        for row in rows {
            let name: String = row.try_get("name").map_err(repo_error)?;
            let value: Option<String> = row.try_get("value").map_err(repo_error)?;
            if let Some(value) = value {
                map.insert(name, unquote_setting(&value));
            }
        }
        let app_title = map
            .get("app_title")
            .filter(|value| !value.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| "OpenProject".to_string());
        let user_format = map
            .get("user_format")
            .filter(|value| !value.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| "firstname_lastname".to_string());
        Ok(InstanceSettings {
            app_title,
            user_format,
        })
    }

    async fn user_profile(&self, id: i64) -> Result<Option<UserProfile>, RepoError> {
        let sql = "SELECT id, login, admin, status, language, firstname, lastname, mail, identity_url, to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM users WHERE id = $1 AND \"type\" = 'User' AND status <> 5 LIMIT 1";
        let row = sqlx::query(sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        match row {
            None => Ok(None),
            Some(row) => Ok(Some(UserProfile {
                id: row.try_get("id").map_err(repo_error)?,
                login: row.try_get("login").map_err(repo_error)?,
                admin: row.try_get("admin").map_err(repo_error)?,
                status: row.try_get("status").map_err(repo_error)?,
                language: row.try_get("language").map_err(repo_error)?,
                firstname: row.try_get("firstname").map_err(repo_error)?,
                lastname: row.try_get("lastname").map_err(repo_error)?,
                mail: row.try_get("mail").map_err(repo_error)?,
                identity_url: row.try_get("identity_url").map_err(repo_error)?,
                created_at: row.try_get("created_at_iso").map_err(repo_error)?,
                updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
            })),
        }
    }

    async fn visible_user_profile(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<UserProfile>, RepoError> {
        let sql = "SELECT u.id, u.login, u.admin, u.status, u.language, u.firstname, u.lastname, u.mail, u.identity_url, to_char(u.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(u.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM users u WHERE u.id = $2 AND u.\"type\" = 'User' AND u.status <> 5 AND ($3::boolean OR EXISTS (SELECT 1 FROM members gm JOIN member_roles gmr ON gmr.member_id = gm.id JOIN role_permissions grp ON grp.role_id = gmr.role_id WHERE gm.user_id = $1 AND gm.project_id IS NULL AND gm.entity_type IS NULL AND gm.entity_id IS NULL AND grp.permission = 'view_all_principals') OR EXISTS (SELECT 1 FROM roles gr JOIN role_permissions grp ON grp.role_id = gr.id WHERE gr.builtin = 8 AND grp.permission = 'view_all_principals') OR u.id = $1 OR EXISTS (SELECT 1 FROM members m JOIN projects p ON p.id = m.project_id AND p.active = true WHERE m.user_id = u.id AND (p.public = true OR EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = $1 AND m2.project_id = p.id))) OR EXISTS (SELECT 1 FROM group_users g1 JOIN group_users g2 ON g2.group_id = g1.group_id WHERE g1.user_id = $1 AND g2.user_id = u.id)) LIMIT 1";
        let row = sqlx::query(sql)
            .bind(viewer.id)
            .bind(id)
            .bind(viewer.active_admin())
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        match row {
            None => Ok(None),
            Some(row) => Ok(Some(UserProfile {
                id: row.try_get("id").map_err(repo_error)?,
                login: row.try_get("login").map_err(repo_error)?,
                admin: row.try_get("admin").map_err(repo_error)?,
                status: row.try_get("status").map_err(repo_error)?,
                language: row.try_get("language").map_err(repo_error)?,
                firstname: row.try_get("firstname").map_err(repo_error)?,
                lastname: row.try_get("lastname").map_err(repo_error)?,
                mail: row.try_get("mail").map_err(repo_error)?,
                identity_url: row.try_get("identity_url").map_err(repo_error)?,
                created_at: row.try_get("created_at_iso").map_err(repo_error)?,
                updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
            })),
        }
    }

    async fn user_can_view_members_in_any_project(
        &self,
        user: &UserRecord,
    ) -> Result<bool, RepoError> {
        if !user.authorizable() {
            return Ok(false);
        }
        if user.active_admin() {
            let exists = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM projects WHERE active = true)",
            )
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
            return Ok(exists);
        }
        if user.is_anonymous() {
            let exists = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM projects p JOIN roles r ON r.builtin = 2 JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN ('view_members', 'manage_members') WHERE p.active = true AND p.public = true)",
            )
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
            return Ok(exists);
        }
        let exists = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM projects p WHERE p.active = true AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission IN ('view_members', 'manage_members') WHERE m.user_id = $1 AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL) OR (p.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = $1 AND m2.project_id = p.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN ('view_members', 'manage_members') WHERE r.builtin = 1))))",
        )
        .bind(user.id)
        .fetch_one(&self.pool)
        .await
        .map_err(repo_error)?;
        Ok(exists)
    }

    async fn user_has_types_permission_in_any_project(
        &self,
        user: &UserRecord,
    ) -> Result<bool, RepoError> {
        if !user.authorizable() {
            return Ok(false);
        }
        if user.active_admin() {
            let exists = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' WHERE p.active = true)",
            )
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
            return Ok(exists);
        }
        if user.is_anonymous() {
            let exists = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' JOIN roles r ON r.builtin = 2 JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN ('view_work_packages', 'manage_types') WHERE p.active = true AND p.public = true)",
            )
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
            return Ok(exists);
        }
        let exists = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' WHERE p.active = true AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission IN ('view_work_packages', 'manage_types') WHERE m.user_id = $1 AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL) OR (p.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = $1 AND m2.project_id = p.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN ('view_work_packages', 'manage_types') WHERE r.builtin = 1))))",
        )
        .bind(user.id)
        .fetch_one(&self.pool)
        .await
        .map_err(repo_error)?;
        Ok(exists)
    }

    async fn list_types(&self) -> Result<Vec<TypeView>, RepoError> {
        let sql = "SELECT t.id, t.name, t.description, c.hexcode AS color_hexcode, t.position, t.is_milestone, EXISTS (SELECT 1 FROM type_variants v WHERE v.type_id = t.id AND v.enabled_in_new_projects) AS is_default, to_char(t.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(t.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM types t LEFT JOIN colors c ON c.id = t.color_id ORDER BY t.position ASC";
        let rows = sqlx::query(sql)
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?;
        rows.iter().map(type_from_row).collect()
    }

    async fn filter_principal_ids(
        &self,
        viewer: &UserRecord,
        project_id: Option<i64>,
        user_only: bool,
    ) -> Result<Vec<i64>, RepoError> {
        let type_clause = if user_only {
            "u.\"type\" = 'User'"
        } else {
            "u.\"type\" NOT IN ('SystemUser', 'AnonymousUser', 'DeletedUser', 'ServiceAccount')"
        };
        let rows = if let Some(project_id) = project_id {
            let sql = format!(
                "SELECT DISTINCT u.id FROM members m JOIN users u ON u.id = m.user_id WHERE m.project_id = $1 AND {type_clause} AND u.status NOT IN (3, 5) ORDER BY u.id ASC"
            );
            sqlx::query(&sql)
                .bind(project_id)
                .fetch_all(&self.pool)
                .await
                .map_err(repo_error)?
        } else {
            let can_view_all = if viewer.active_admin() {
                true
            } else {
                sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS (SELECT 1 FROM members gm JOIN member_roles gmr ON gmr.member_id = gm.id JOIN role_permissions grp ON grp.role_id = gmr.role_id WHERE gm.user_id = $1 AND gm.project_id IS NULL AND gm.entity_type IS NULL AND gm.entity_id IS NULL AND grp.permission = 'view_all_principals') OR EXISTS (SELECT 1 FROM roles gr JOIN role_permissions grp ON grp.role_id = gr.id WHERE gr.builtin = 8 AND grp.permission = 'view_all_principals')",
                )
                .bind(viewer.id)
                .fetch_one(&self.pool)
                .await
                .map_err(repo_error)?
            };
            if can_view_all {
                let sql = format!(
                    "SELECT u.id FROM users u WHERE u.status <> 5 AND {type_clause} ORDER BY u.id ASC"
                );
                sqlx::query(&sql)
                    .fetch_all(&self.pool)
                    .await
                    .map_err(repo_error)?
            } else {
                let sql = format!(
                    "SELECT DISTINCT u.id FROM users u WHERE u.status <> 5 AND {type_clause} AND (u.id = $1 OR EXISTS (SELECT 1 FROM members m WHERE m.user_id = u.id AND m.project_id IN (SELECT p.id FROM projects p WHERE p.active = true AND (p.public = true OR EXISTS (SELECT 1 FROM members vm WHERE vm.user_id = $1 AND vm.project_id = p.id)))) OR EXISTS (SELECT 1 FROM group_users g1 JOIN group_users g2 ON g2.group_id = g1.group_id WHERE g1.user_id = $1 AND g2.user_id = u.id) OR EXISTS (SELECT 1 FROM group_users gg WHERE gg.user_id = $1 AND gg.group_id = u.id)) ORDER BY u.id ASC"
                );
                sqlx::query(&sql)
                    .bind(viewer.id)
                    .fetch_all(&self.pool)
                    .await
                    .map_err(repo_error)?
            }
        };
        let mut ids = Vec::with_capacity(rows.len());
        for row in &rows {
            ids.push(row.try_get("id").map_err(repo_error)?);
        }
        Ok(ids)
    }

    async fn can_view_work_package_watchers(
        &self,
        viewer: &UserRecord,
        project_id: Option<i64>,
    ) -> Result<bool, RepoError> {
        if !viewer.authorizable() {
            return Ok(false);
        }
        if viewer.active_admin() {
            return Ok(true);
        }
        if let Some(project_id) = project_id {
            let permissions = self.project_permissions(viewer, project_id).await?;
            return Ok(permissions
                .iter()
                .any(|permission| permission == "view_work_package_watchers"));
        }
        let exists = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM projects p WHERE p.active = true AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission = 'view_work_package_watchers' WHERE m.user_id = $1 AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL) OR (p.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = $1 AND m2.project_id = p.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_work_package_watchers' WHERE r.builtin = 1))))",
        )
        .bind(viewer.id)
        .fetch_one(&self.pool)
        .await
        .map_err(repo_error)?;
        Ok(exists)
    }

    async fn group_member_user_ids(&self, group_ids: &[i64]) -> Result<Vec<i64>, RepoError> {
        if group_ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows = sqlx::query(
            "SELECT DISTINCT user_id FROM group_users WHERE group_id = ANY($1) ORDER BY user_id ASC",
        )
        .bind(group_ids)
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        let mut ids = Vec::with_capacity(rows.len());
        for row in &rows {
            ids.push(row.try_get("user_id").map_err(repo_error)?);
        }
        Ok(ids)
    }

    async fn assigned_role_ids(&self) -> Result<Vec<i64>, RepoError> {
        let rows = sqlx::query(
            "SELECT DISTINCT r.id FROM roles r JOIN role_permissions rp ON rp.role_id = r.id WHERE rp.permission = 'work_package_assigned' ORDER BY r.id ASC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        let mut ids = Vec::with_capacity(rows.len());
        for row in &rows {
            ids.push(row.try_get("id").map_err(repo_error)?);
        }
        Ok(ids)
    }

    async fn role_member_user_ids(
        &self,
        role_ids: &[i64],
        project_id: Option<i64>,
    ) -> Result<Vec<i64>, RepoError> {
        if role_ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows = if let Some(project_id) = project_id {
            sqlx::query(
                "SELECT DISTINCT m.user_id FROM members m JOIN member_roles mr ON mr.member_id = m.id WHERE mr.role_id = ANY($1) AND m.project_id = $2 ORDER BY m.user_id ASC",
            )
            .bind(role_ids)
            .bind(project_id)
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?
        } else {
            sqlx::query(
                "SELECT DISTINCT m.user_id FROM members m JOIN member_roles mr ON mr.member_id = m.id WHERE mr.role_id = ANY($1) ORDER BY m.user_id ASC",
            )
            .bind(role_ids)
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?
        };
        let mut ids = Vec::with_capacity(rows.len());
        for row in &rows {
            ids.push(row.try_get("user_id").map_err(repo_error)?);
        }
        Ok(ids)
    }

    async fn user_group_ids(&self, user_ids: &[i64]) -> Result<Vec<i64>, RepoError> {
        if user_ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows = sqlx::query(
            "SELECT DISTINCT group_id FROM group_users WHERE user_id = ANY($1) ORDER BY group_id ASC",
        )
        .bind(user_ids)
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        let mut ids = Vec::with_capacity(rows.len());
        for row in &rows {
            ids.push(row.try_get("group_id").map_err(repo_error)?);
        }
        Ok(ids)
    }

    async fn shareable_principal_ids(&self, viewer: &UserRecord) -> Result<Vec<i64>, RepoError> {
        let rows = if viewer.active_admin() {
            sqlx::query(
                "SELECT id FROM users WHERE \"type\" IN ('User', 'Group') AND status IN (1, 4) ORDER BY id ASC",
            )
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?
        } else {
            sqlx::query(
                "SELECT DISTINCT u.id FROM users u WHERE u.\"type\" IN ('User', 'Group') AND u.status IN (1, 4) AND (u.id = $1 OR EXISTS (SELECT 1 FROM members m WHERE m.user_id = u.id AND m.project_id IN (SELECT p.id FROM projects p WHERE p.active = true AND (p.public = true OR EXISTS (SELECT 1 FROM members vm WHERE vm.user_id = $1 AND vm.project_id = p.id)))) OR EXISTS (SELECT 1 FROM group_users g1 JOIN group_users g2 ON g2.group_id = g1.group_id WHERE g1.user_id = $1 AND g2.user_id = u.id) OR EXISTS (SELECT 1 FROM group_users gg WHERE gg.user_id = $1 AND gg.group_id = u.id)) ORDER BY u.id ASC",
            )
            .bind(viewer.id)
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?
        };
        let mut ids = Vec::with_capacity(rows.len());
        for row in &rows {
            ids.push(row.try_get("id").map_err(repo_error)?);
        }
        Ok(ids)
    }

    async fn projects_allowed_to_permission(
        &self,
        viewer: &UserRecord,
        permission: &str,
    ) -> Result<Vec<i64>, RepoError> {
        let rows = if viewer.active_admin() {
            sqlx::query("SELECT id FROM projects WHERE active = true ORDER BY id ASC")
                .fetch_all(&self.pool)
                .await
                .map_err(repo_error)?
        } else {
            sqlx::query(
                "SELECT DISTINCT p.id FROM projects p WHERE p.active = true AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id WHERE m.user_id = $1 AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL AND rp.permission = $2) OR (p.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = $1 AND m2.project_id = p.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id WHERE r.builtin = 1 AND rp.permission = $2))) ORDER BY p.id ASC",
            )
            .bind(viewer.id)
            .bind(permission)
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?
        };
        let mut ids = Vec::with_capacity(rows.len());
        for row in &rows {
            ids.push(row.try_get("id").map_err(repo_error)?);
        }
        Ok(ids)
    }

    async fn find_type(&self, id: i64) -> Result<Option<TypeView>, RepoError> {
        let sql = "SELECT t.id, t.name, t.description, c.hexcode AS color_hexcode, t.position, t.is_milestone, EXISTS (SELECT 1 FROM type_variants v WHERE v.type_id = t.id AND v.enabled_in_new_projects) AS is_default, to_char(t.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(t.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM types t LEFT JOIN colors c ON c.id = t.color_id WHERE t.id = $1 LIMIT 1";
        let row = sqlx::query(sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        row.as_ref().map(type_from_row).transpose()
    }

    async fn list_priorities(&self) -> Result<Vec<PriorityView>, RepoError> {
        let sql = "SELECT e.id, e.name, e.position, c.hexcode AS color_hexcode, e.is_default, e.active FROM enumerations e LEFT JOIN colors c ON c.id = e.color_id WHERE e.type = 'IssuePriority' ORDER BY e.position ASC";
        let rows = sqlx::query(sql)
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?;
        rows.iter().map(priority_from_row).collect()
    }

    async fn find_priority(&self, id: i64) -> Result<Option<PriorityView>, RepoError> {
        let sql = "SELECT e.id, e.name, e.position, c.hexcode AS color_hexcode, e.is_default, e.active FROM enumerations e LEFT JOIN colors c ON c.id = e.color_id WHERE e.type = 'IssuePriority' AND e.id = $1 LIMIT 1";
        let row = sqlx::query(sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        row.as_ref().map(priority_from_row).transpose()
    }

    async fn visible_project_detail_record(
        &self,
        viewer: &UserRecord,
        key: &str,
    ) -> Result<Option<ProjectRecord>, RepoError> {
        let sql = "SELECT p.id, p.identifier, p.name, p.active, p.public, p.description, p.status_explanation, p.status_code, p.parent_id, to_char(p.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(p.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso, EXISTS (SELECT 1 FROM favorites f WHERE f.user_id = $1 AND f.favorited_type = 'Project' AND f.favorited_id = p.id) AS favorited FROM projects p WHERE (p.id::text = $2 OR lower(p.identifier) = lower($2)) AND ($3::boolean OR ($4::boolean AND p.active = true AND p.public = true AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_project' WHERE r.builtin = 2)) OR (NOT $4::boolean AND p.active = true AND (p.public = true OR EXISTS (SELECT 1 FROM members m WHERE m.user_id = $1 AND m.project_id = p.id)))) LIMIT 1";
        let row = sqlx::query(sql)
            .bind(viewer.id)
            .bind(key)
            .bind(viewer.active_admin())
            .bind(viewer.is_anonymous())
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        match row {
            None => Ok(None),
            Some(row) => Ok(Some(ProjectRecord {
                id: row.try_get("id").map_err(repo_error)?,
                identifier: row.try_get("identifier").map_err(repo_error)?,
                name: row.try_get("name").map_err(repo_error)?,
                active: row.try_get("active").map_err(repo_error)?,
                public: row.try_get("public").map_err(repo_error)?,
                description: row.try_get("description").map_err(repo_error)?,
                status_explanation: row.try_get("status_explanation").map_err(repo_error)?,
                status_code: row.try_get("status_code").map_err(repo_error)?,
                parent_id: row.try_get("parent_id").map_err(repo_error)?,
                created_at: row.try_get("created_at_iso").map_err(repo_error)?,
                updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
                favorited: row.try_get("favorited").map_err(repo_error)?,
            })),
        }
    }

    async fn project_permissions(
        &self,
        viewer: &UserRecord,
        project_id: i64,
    ) -> Result<Vec<String>, RepoError> {
        if !viewer.authorizable() {
            return Ok(Vec::new());
        }
        let meta = sqlx::query("SELECT active, public FROM projects p WHERE p.id = $1 LIMIT 1")
            .bind(project_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        let Some(meta) = meta else {
            return Ok(Vec::new());
        };
        let active: bool = meta.try_get("active").map_err(repo_error)?;
        let public: bool = meta.try_get("public").map_err(repo_error)?;
        if !active {
            return Ok(Vec::new());
        }
        let modules = self.project_enabled_modules(project_id).await?;
        if viewer.active_admin() {
            return Ok(PROJECT_PERMISSION_NAMES
                .iter()
                .filter(|permission| permission_enabled_for_modules(permission, &modules))
                .map(|permission| (*permission).to_string())
                .collect());
        }
        let builtin = if viewer.is_anonymous() { 2 } else { 1 };
        let sql = "SELECT DISTINCT rp.permission FROM role_permissions rp WHERE (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id WHERE m.user_id = $1 AND m.project_id = $2 AND m.entity_type IS NULL AND m.entity_id IS NULL AND mr.role_id = rp.role_id) OR ($3::boolean AND EXISTS (SELECT 1 FROM roles r WHERE r.builtin = $4 AND r.id = rp.role_id) AND ($4 = 2 OR NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = $1 AND m2.project_id = $2 AND m2.entity_type IS NULL AND m2.entity_id IS NULL))))";
        let rows = sqlx::query(sql)
            .bind(viewer.id)
            .bind(project_id)
            .bind(public)
            .bind(builtin)
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?;
        let mut permissions: Vec<String> = Vec::new();
        for row in rows {
            let permission: String = row.try_get("permission").map_err(repo_error)?;
            if PROJECT_PERMISSION_NAMES.contains(&permission.as_str())
                && permission_enabled_for_modules(&permission, &modules)
                && !permissions.contains(&permission)
            {
                permissions.push(permission);
            }
        }
        Ok(permissions)
    }

    async fn work_package_permissions(
        &self,
        viewer: &UserRecord,
        project_id: i64,
        work_package_id: i64,
    ) -> Result<Vec<String>, RepoError> {
        let mut permissions = self.project_permissions(viewer, project_id).await?;
        if !viewer.authorizable() || viewer.active_admin() {
            return Ok(permissions);
        }
        let modules = self.project_enabled_modules(project_id).await?;
        if !modules
            .iter()
            .any(|module| module == "work_package_tracking")
        {
            return Ok(permissions);
        }
        let rows = sqlx::query(
            "SELECT DISTINCT rp.permission FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id WHERE m.user_id = $1 AND m.project_id = $2 AND m.entity_type = 'WorkPackage' AND m.entity_id = $3",
        )
        .bind(viewer.id)
        .bind(project_id)
        .bind(work_package_id)
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        for row in rows {
            let permission: String = row.try_get("permission").map_err(repo_error)?;
            if PROJECT_PERMISSION_NAMES.contains(&permission.as_str())
                && permission_enabled_for_modules(&permission, &modules)
                && !permissions.contains(&permission)
            {
                permissions.push(permission);
            }
        }
        Ok(permissions)
    }

    async fn user_has_view_meetings_in_any_project(
        &self,
        user: &UserRecord,
    ) -> Result<bool, RepoError> {
        if !user.authorizable() {
            return Ok(false);
        }
        if user.active_admin() {
            let exists = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM projects p WHERE p.active = true AND EXISTS (SELECT 1 FROM enabled_modules em WHERE em.project_id = p.id AND em.name = 'meetings'))",
            )
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
            return Ok(exists);
        }
        if user.is_anonymous() {
            let exists = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM projects p WHERE p.active = true AND p.public = true AND EXISTS (SELECT 1 FROM enabled_modules em WHERE em.project_id = p.id AND em.name = 'meetings') AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_meetings' WHERE r.builtin = 2))",
            )
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
            return Ok(exists);
        }
        let exists = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM projects p WHERE p.active = true AND EXISTS (SELECT 1 FROM enabled_modules em WHERE em.project_id = p.id AND em.name = 'meetings') AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission = 'view_meetings' WHERE m.user_id = $1 AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL) OR (p.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = $1 AND m2.project_id = p.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_meetings' WHERE r.builtin = 1))))",
        )
        .bind(user.id)
        .fetch_one(&self.pool)
        .await
        .map_err(repo_error)?;
        Ok(exists)
    }

    async fn list_users_page(
        &self,
        filters: &[UserListFilter],
        orders: &[ListOrder],
        user_format: &str,
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<UserProfile>), RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let mut conditions: Vec<String> = vec![
            "u.\"type\" = 'User'".to_string(),
            "u.status <> 5".to_string(),
        ];
        let (block_threshold, block_minutes) = if filters
            .iter()
            .any(|filter| matches!(filter, UserListFilter::BlockedEquals(_)))
        {
            self.brute_force_settings().await?
        } else {
            (0, 0)
        };
        apply_user_list_filters(
            filters,
            user_format,
            block_threshold,
            block_minutes,
            &mut conditions,
            &mut binds,
        );
        let where_sql = conditions.join(" AND ");
        let joins = user_list_join_sql(orders);
        let count_sql = format!("SELECT COUNT(*) FROM users u{joins} WHERE {where_sql}");
        let total = fetch_scalar_i64_bound(&count_sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        if limit <= 0 {
            return Ok((total, Vec::new()));
        }
        let order_sql = user_list_order_sql(orders, user_format);
        let mut select_binds = binds.clone();
        let limit_ph = next_ph(&mut select_binds, SqlBind::Int(limit));
        let offset_ph = next_ph(&mut select_binds, SqlBind::Int(offset));
        let sql = format!(
            "SELECT u.id, u.login, u.admin, u.status, u.language, u.firstname, u.lastname, u.mail, u.identity_url, to_char(u.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(u.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM users u{joins} WHERE {where_sql} ORDER BY {order_sql} LIMIT {limit_ph} OFFSET {offset_ph}"
        );
        let rows = fetch_all_bound(&sql, &select_binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let mut profiles = Vec::with_capacity(rows.len());
        for row in &rows {
            profiles.push(user_profile_from_row(row)?);
        }
        Ok((total, profiles))
    }

    async fn list_projects_page(
        &self,
        viewer: &UserRecord,
        filters: &[ProjectListFilter],
        orders: &[ListOrder],
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<ProjectRecord>), RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let viewer_ph = next_ph(&mut binds, SqlBind::Int(viewer.id));
        let admin_ph = next_ph(&mut binds, SqlBind::Bool(viewer.active_admin()));
        let anonymous_ph = next_ph(&mut binds, SqlBind::Bool(viewer.is_anonymous()));
        let mut conditions: Vec<String> = vec![format!(
            "({admin_ph}::boolean OR ({anonymous_ph}::boolean AND p.active = true AND p.public = true AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_project' WHERE r.builtin = 2)) OR (NOT {anonymous_ph}::boolean AND p.active = true AND (p.public = true OR EXISTS (SELECT 1 FROM members m WHERE m.user_id = {viewer_ph} AND m.project_id = p.id))))"
        )];
        for filter in filters {
            match filter {
                ProjectListFilter::ActiveEquals(value) => {
                    conditions.push(if *value {
                        "p.active = true".to_string()
                    } else {
                        "p.active = false".to_string()
                    });
                }
                ProjectListFilter::PublicEquals(value) => {
                    if *value {
                        conditions.push("p.public = true".to_string());
                    } else {
                        conditions.push("(p.public IS NULL OR p.public = false)".to_string());
                    }
                }
                ProjectListFilter::TemplatedEquals(value) => {
                    if *value {
                        conditions.push("p.templated = true".to_string());
                    } else {
                        conditions.push("(p.templated IS NULL OR p.templated = false)".to_string());
                    }
                }
                ProjectListFilter::FavoritedEquals(value) => {
                    let exists = format!(
                        "EXISTS (SELECT 1 FROM favorites f WHERE f.user_id = {viewer_ph} AND f.favorited_type = 'Project' AND f.favorited_id = p.id)"
                    );
                    if *value {
                        conditions.push(exists);
                    } else {
                        conditions.push(format!("NOT {exists}"));
                    }
                }
                ProjectListFilter::ProjectStatusIn(ids, include_null) => {
                    if ids.is_empty() {
                        if *include_null {
                            conditions.push("p.status_code IS NULL".to_string());
                        } else {
                            conditions.push("1 = 0".to_string());
                        }
                    } else {
                        let placeholders = int_in_clause_i64(ids, &mut binds);
                        if *include_null {
                            conditions.push(format!(
                                "(p.status_code IS NULL OR p.status_code IN ({placeholders}))"
                            ));
                        } else {
                            conditions.push(format!("p.status_code IN ({placeholders})"));
                        }
                    }
                }
                ProjectListFilter::ProjectStatusNotIn(ids) => {
                    if ids.is_empty() {
                        conditions.push("1 = 1".to_string());
                    } else {
                        let placeholders = int_in_clause_i64(ids, &mut binds);
                        conditions.push(format!(
                            "(p.status_code IS NULL OR p.status_code NOT IN ({placeholders}))"
                        ));
                    }
                }
                ProjectListFilter::ProjectStatusAny => {
                    conditions.push("p.status_code IS NOT NULL".to_string());
                }
                ProjectListFilter::ProjectStatusNone => {
                    conditions.push("p.status_code IS NULL".to_string());
                }
                ProjectListFilter::NameEquals(values) => {
                    if values.is_empty() {
                        conditions.push("1 = 0".to_string());
                    } else {
                        let lowered: Vec<String> =
                            values.iter().map(|value| value.to_lowercase()).collect();
                        conditions.push(format!(
                            "LOWER(p.name) IN ({})",
                            text_in_clause(&lowered, &mut binds)
                        ));
                    }
                }
                ProjectListFilter::NameNotEquals(values) => {
                    if !values.is_empty() {
                        let lowered: Vec<String> =
                            values.iter().map(|value| value.to_lowercase()).collect();
                        conditions.push(format!(
                            "LOWER(p.name) NOT IN ({})",
                            text_in_clause(&lowered, &mut binds)
                        ));
                    }
                }
                ProjectListFilter::NameContains(value) => {
                    let pattern = format!("%{}%", value.to_lowercase());
                    let ph = next_ph(&mut binds, SqlBind::Text(pattern));
                    conditions.push(format!("LOWER(p.name) LIKE {ph}"));
                }
                ProjectListFilter::NameNotContains(value) => {
                    let pattern = format!("%{}%", value.to_lowercase());
                    let ph = next_ph(&mut binds, SqlBind::Text(pattern));
                    conditions.push(format!("LOWER(p.name) NOT LIKE {ph}"));
                }
                ProjectListFilter::IdIn(ids) => {
                    if ids.is_empty() {
                        conditions.push("1 = 0".to_string());
                    } else {
                        conditions
                            .push(format!("p.id IN ({})", int_in_clause_i64(ids, &mut binds)));
                    }
                }
                ProjectListFilter::IdNotIn(ids) => {
                    if ids.is_empty() {
                        conditions.push("1 = 1".to_string());
                    } else {
                        conditions.push(format!(
                            "p.id NOT IN ({})",
                            int_in_clause_i64(ids, &mut binds)
                        ));
                    }
                }
                ProjectListFilter::NameIdentifierEquals(values) => {
                    let mut clauses: Vec<String> = Vec::new();
                    for value in values {
                        let ph = next_ph(&mut binds, SqlBind::Text(value.to_lowercase()));
                        clauses.push(format!(
                            "(LOWER(p.identifier) = {ph} OR LOWER(p.name) = {ph})"
                        ));
                    }
                    if clauses.is_empty() {
                        conditions.push("1 = 0".to_string());
                    } else {
                        conditions.push(format!("({})", clauses.join(" OR ")));
                    }
                }
                ProjectListFilter::NameIdentifierNotEquals(values) => {
                    let mut clauses: Vec<String> = Vec::new();
                    for value in values {
                        let ph = next_ph(&mut binds, SqlBind::Text(value.to_lowercase()));
                        clauses.push(format!(
                            "(LOWER(p.identifier) = {ph} OR LOWER(p.name) = {ph})"
                        ));
                    }
                    if clauses.is_empty() {
                        conditions.push("1 = 1".to_string());
                    } else {
                        conditions.push(format!("NOT ({})", clauses.join(" OR ")));
                    }
                }
                ProjectListFilter::NameIdentifierContains(values) => {
                    let mut clauses: Vec<String> = Vec::new();
                    for value in values {
                        let pattern = format!("%{}%", value.to_lowercase());
                        let ph = next_ph(&mut binds, SqlBind::Text(pattern));
                        clauses.push(format!(
                            "(LOWER(p.identifier) LIKE {ph} OR LOWER(p.name) LIKE {ph})"
                        ));
                    }
                    if clauses.is_empty() {
                        conditions.push("1 = 0".to_string());
                    } else {
                        conditions.push(format!("({})", clauses.join(" OR ")));
                    }
                }
                ProjectListFilter::NameIdentifierNotContains(values) => {
                    let mut clauses: Vec<String> = Vec::new();
                    for value in values {
                        let pattern = format!("%{}%", value.to_lowercase());
                        let ph = next_ph(&mut binds, SqlBind::Text(pattern));
                        clauses.push(format!(
                            "(LOWER(p.identifier) LIKE {ph} OR LOWER(p.name) LIKE {ph})"
                        ));
                    }
                    if clauses.is_empty() {
                        conditions.push("1 = 1".to_string());
                    } else {
                        conditions.push(format!("NOT ({})", clauses.join(" OR ")));
                    }
                }
                ProjectListFilter::MemberOf(value) => {
                    let membership = format!(
                        "(p.active = true AND EXISTS (SELECT 1 FROM members m WHERE m.user_id = {viewer_ph} AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL))"
                    );
                    if *value {
                        conditions.push(membership);
                    } else {
                        conditions.push(format!("NOT {membership}"));
                    }
                }
                ProjectListFilter::PrincipalIn(ids) => {
                    if ids.is_empty() {
                        conditions.push("1 = 0".to_string());
                    } else {
                        let placeholders = int_in_clause_i64(ids, &mut binds);
                        conditions.push(format!(
                            "EXISTS (SELECT 1 FROM members m WHERE m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL AND m.user_id IN ({placeholders}))"
                        ));
                    }
                }
                ProjectListFilter::PrincipalNotIn(ids) => {
                    if ids.is_empty() {
                        conditions.push("1 = 1".to_string());
                    } else {
                        let placeholders = int_in_clause_i64(ids, &mut binds);
                        conditions.push(format!(
                            "NOT EXISTS (SELECT 1 FROM members m WHERE m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL AND m.user_id IN ({placeholders}))"
                        ));
                    }
                }
                ProjectListFilter::PrincipalAny => {
                    conditions.push(
                        "EXISTS (SELECT 1 FROM members m WHERE m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL)"
                            .to_string(),
                    );
                }
                ProjectListFilter::PrincipalNone => {
                    conditions.push(
                        "NOT EXISTS (SELECT 1 FROM members m WHERE m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL)"
                            .to_string(),
                    );
                }
                ProjectListFilter::VisibleToUser(user_id) => {
                    let tid = next_ph(&mut binds, SqlBind::Int(*user_id));
                    conditions.push(format!(
                        "(EXISTS (SELECT 1 FROM users tu WHERE tu.id = {tid} AND tu.admin = true AND tu.status = 1) OR (EXISTS (SELECT 1 FROM users tu WHERE tu.id = {tid} AND tu.type = 'AnonymousUser') AND p.active = true AND p.public = true AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_project' WHERE r.builtin = 2)) OR (NOT EXISTS (SELECT 1 FROM users tu WHERE tu.id = {tid} AND ((tu.admin = true AND tu.status = 1) OR tu.type = 'AnonymousUser')) AND p.active = true AND (p.public = true OR EXISTS (SELECT 1 FROM members m WHERE m.user_id = {tid} AND m.project_id = p.id))))"
                    ));
                }
                ProjectListFilter::TypeaheadContains(values) => {
                    let mut clauses: Vec<String> = Vec::new();
                    for value in values {
                        let pattern = format!("%{}%", value.to_lowercase());
                        let ph = next_ph(&mut binds, SqlBind::Text(pattern));
                        clauses.push(format!(
                            "(LOWER(p.identifier) LIKE {ph} OR LOWER(p.name) LIKE {ph})"
                        ));
                    }
                    if clauses.is_empty() {
                        conditions.push("1 = 0".to_string());
                    } else {
                        conditions.push(format!("({})", clauses.join(" OR ")));
                    }
                }
                ProjectListFilter::TypeaheadAllTerms(terms) => {
                    let mut clauses: Vec<String> = Vec::new();
                    for term in terms {
                        let pattern = format!("%{}%", term.to_lowercase());
                        let ph = next_ph(&mut binds, SqlBind::Text(pattern));
                        clauses.push(format!(
                            "(LOWER(p.identifier) LIKE {ph} OR LOWER(p.name) LIKE {ph})"
                        ));
                    }
                    if clauses.is_empty() {
                        conditions.push("1 = 0".to_string());
                    } else {
                        conditions.push(format!("({})", clauses.join(" AND ")));
                    }
                }
                ProjectListFilter::CreatedAtFrom(value) => {
                    let ph = next_ph(&mut binds, SqlBind::Text(value.clone()));
                    conditions.push(format!(
                        "p.created_at >= (({ph}::date)::timestamp AT TIME ZONE 'UTC')"
                    ));
                }
                ProjectListFilter::CreatedAtTo(value, end_of_day_upper) => {
                    let ph = next_ph(&mut binds, SqlBind::Text(value.clone()));
                    if *end_of_day_upper {
                        conditions.push(format!(
                            "p.created_at <= ((({ph}::date)::timestamp AT TIME ZONE 'UTC') + INTERVAL '1 day')"
                        ));
                    } else {
                        conditions.push(format!(
                            "p.created_at <= (({ph}::date)::timestamp AT TIME ZONE 'UTC')"
                        ));
                    }
                }
                ProjectListFilter::UpdatedAtFrom(value) => {
                    let ph = next_ph(&mut binds, SqlBind::Text(value.clone()));
                    conditions.push(format!(
                        "p.updated_at >= (({ph}::date)::timestamp AT TIME ZONE 'UTC')"
                    ));
                }
                ProjectListFilter::UpdatedAtTo(value, end_of_day_upper) => {
                    let ph = next_ph(&mut binds, SqlBind::Text(value.clone()));
                    if *end_of_day_upper {
                        conditions.push(format!(
                            "p.updated_at <= ((({ph}::date)::timestamp AT TIME ZONE 'UTC') + INTERVAL '1 day')"
                        ));
                    } else {
                        conditions.push(format!(
                            "p.updated_at <= (({ph}::date)::timestamp AT TIME ZONE 'UTC')"
                        ));
                    }
                }
                ProjectListFilter::LatestActivityFrom(value) => {
                    let ph = next_ph(&mut binds, SqlBind::Text(value.clone()));
                    conditions.push(format!(
                        "{} >= (({ph}::date)::timestamp AT TIME ZONE 'UTC')",
                        project_latest_activity_sql("p")
                    ));
                }
                ProjectListFilter::LatestActivityTo(value, end_of_day_upper) => {
                    let ph = next_ph(&mut binds, SqlBind::Text(value.clone()));
                    let expr = project_latest_activity_sql("p");
                    if *end_of_day_upper {
                        conditions.push(format!(
                            "{expr} <= ((({ph}::date)::timestamp AT TIME ZONE 'UTC') + INTERVAL '1 day')"
                        ));
                    } else {
                        conditions.push(format!(
                            "{expr} <= (({ph}::date)::timestamp AT TIME ZONE 'UTC')"
                        ));
                    }
                }
                ProjectListFilter::ParentIn(ids, include_null) => {
                    if ids.is_empty() {
                        if *include_null {
                            conditions.push("p.parent_id IS NULL".to_string());
                        } else {
                            conditions.push("1 = 0".to_string());
                        }
                    } else {
                        let placeholders = int_in_clause_i64(ids, &mut binds);
                        if *include_null {
                            conditions.push(format!(
                                "(p.parent_id IS NULL OR p.parent_id IN ({placeholders}))"
                            ));
                        } else {
                            conditions.push(format!("p.parent_id IN ({placeholders})"));
                        }
                    }
                }
                ProjectListFilter::ParentNotIn(ids) => {
                    if ids.is_empty() {
                        conditions.push("1 = 1".to_string());
                    } else {
                        let placeholders = int_in_clause_i64(ids, &mut binds);
                        conditions.push(format!(
                            "(p.parent_id IS NULL OR p.parent_id NOT IN ({placeholders}))"
                        ));
                    }
                }
                ProjectListFilter::ParentAny => {
                    conditions.push("p.parent_id IS NOT NULL".to_string());
                }
                ProjectListFilter::ParentNone => {
                    conditions.push("p.parent_id IS NULL".to_string());
                }
                ProjectListFilter::AncestorIn(ids) => {
                    if ids.is_empty() {
                        conditions.push("1 = 0".to_string());
                    } else {
                        let placeholders = int_in_clause_i64(ids, &mut binds);
                        conditions.push(format!(
                            "EXISTS (SELECT 1 FROM projects ancestors WHERE ancestors.id IN ({placeholders}) AND p.lft > ancestors.lft AND p.rgt < ancestors.rgt)"
                        ));
                    }
                }
                ProjectListFilter::AncestorNotIn(ids) => {
                    if ids.is_empty() {
                        conditions.push("1 = 1".to_string());
                    } else {
                        let placeholders = int_in_clause_i64(ids, &mut binds);
                        conditions.push(format!(
                            "NOT EXISTS (SELECT 1 FROM projects ancestors WHERE ancestors.id IN ({placeholders}) AND p.lft > ancestors.lft AND p.rgt < ancestors.rgt)"
                        ));
                    }
                }
                ProjectListFilter::AvailableProjectAttributes { negated, ids } => {
                    let condition = if ids.is_empty() {
                        if *negated {
                            "1 = 1".to_string()
                        } else {
                            "1 = 0".to_string()
                        }
                    } else {
                        let placeholders = int_in_clause_i64(ids, &mut binds);
                        let subquery = format!(
                            "SELECT project_id FROM project_custom_field_project_mappings WHERE custom_field_id IN ({placeholders})"
                        );
                        if *negated {
                            format!("p.id NOT IN ({subquery})")
                        } else {
                            format!("p.id IN ({subquery})")
                        }
                    };
                    conditions.push(condition);
                }
                ProjectListFilter::AvailableCustomFieldsProjects { negated, ids } => {
                    if ids.is_empty() {
                        conditions.push(if *negated {
                            "1 = 1".to_string()
                        } else {
                            "1 = 0".to_string()
                        });
                    } else {
                        let placeholders = int_in_clause_i64(ids, &mut binds);
                        let exists = format!(
                            "EXISTS (SELECT 1 FROM project_types pt LEFT JOIN type_variants variant_form ON variant_form.id = pt.variant_id JOIN form_configuration_attributes fca ON fca.form_configuration_id = variant_form.form_configuration_id AND fca.form_configuration_group_id IS NOT NULL AND fca.custom_field_id IN ({placeholders}) AND ('custom_field_' || fca.custom_field_id) <> ALL (COALESCE(variant_form.form_configuration_excluded_elements, ARRAY[]::text[])) WHERE pt.project_id = p.id)"
                        );
                        conditions.push(if *negated {
                            format!("NOT {exists}")
                        } else {
                            exists
                        });
                    }
                }
                ProjectListFilter::ProjectSpecificValues { ids } => {
                    if ids.is_empty() {
                        conditions.push("1 = 0".to_string());
                    } else {
                        let placeholders = int_in_clause_i64(ids, &mut binds);
                        conditions.push(format!(
                            "p.id IN (SELECT project_id FROM custom_field_project_specific_value_restrictions WHERE custom_field_id IN ({placeholders}))"
                        ));
                    }
                }
                ProjectListFilter::WorkspaceAncestorFilter {
                    workspace_type,
                    operator,
                    ids,
                } => {
                    let base = format!(
                        "p.lft > ancestors.lft AND p.rgt < ancestors.rgt AND ancestors.workspace_type = '{workspace_type}'"
                    );
                    let with_ids = |binds: &mut Vec<SqlBind>| -> String {
                        if ids.is_empty() {
                            "1 = 0".to_string()
                        } else {
                            format!(
                                "{base} AND ancestors.id IN ({})",
                                int_in_clause_i64(ids, binds)
                            )
                        }
                    };
                    match operator {
                        WorkspaceAncestorOperator::Equals => {
                            let inner = with_ids(&mut binds);
                            if ids.is_empty() {
                                conditions.push("1 = 0".to_string());
                            } else {
                                conditions.push(format!(
                                    "EXISTS (SELECT 1 FROM projects ancestors WHERE {inner})"
                                ));
                            }
                        }
                        WorkspaceAncestorOperator::NotEquals => {
                            if ids.is_empty() {
                                conditions.push("1 = 1".to_string());
                            } else {
                                let inner = with_ids(&mut binds);
                                conditions.push(format!(
                                    "NOT EXISTS (SELECT 1 FROM projects ancestors WHERE {inner})"
                                ));
                            }
                        }
                        WorkspaceAncestorOperator::Any => {
                            conditions.push(format!(
                                "EXISTS (SELECT 1 FROM projects ancestors WHERE {base})"
                            ));
                        }
                        WorkspaceAncestorOperator::None => {
                            conditions.push(format!(
                                "NOT EXISTS (SELECT 1 FROM projects ancestors WHERE {base})"
                            ));
                        }
                    }
                }
                ProjectListFilter::ProjectTypeFilter {
                    column,
                    negated,
                    ids,
                    include_null,
                } => {
                    let column_name = match column {
                        ProjectTypeColumn::Type => "type_id",
                        ProjectTypeColumn::Variant => "variant_id",
                    };
                    let inner = if ids.is_empty() {
                        if *include_null {
                            format!("pt.{column_name} IS NULL")
                        } else {
                            "1 = 0".to_string()
                        }
                    } else {
                        let placeholders = int_in_clause_i64(ids, &mut binds);
                        if *include_null {
                            format!("(pt.{column_name} IS NULL OR pt.{column_name} IN ({placeholders}))")
                        } else {
                            format!("pt.{column_name} IN ({placeholders})")
                        }
                    };
                    let exists = format!(
                        "EXISTS (SELECT 1 FROM project_types pt WHERE pt.project_id = p.id AND ({inner}))"
                    );
                    if *negated {
                        conditions.push(format!("NOT {exists}"));
                    } else {
                        conditions.push(exists);
                    }
                }
                ProjectListFilter::ProjectPhase {
                    definition_id,
                    condition,
                } => {
                    let permission_clause = project_permission_visibility_clause(
                        &mut binds,
                        viewer,
                        "view_project_phases",
                    );
                    let mut phase_conditions: Vec<String> = vec![
                        "pp.project_id = p.id".to_string(),
                        "pp.active = true".to_string(),
                        permission_clause,
                    ];
                    if let Some(definition_id) = definition_id {
                        let ph = next_ph(&mut binds, SqlBind::Int(*definition_id));
                        phase_conditions.push(format!("pp.definition_id = {ph}"));
                    }
                    match condition {
                        ProjectPhaseCondition::OnDate(date) => {
                            let start_ph = next_ph(&mut binds, SqlBind::Text(date.clone()));
                            phase_conditions.push(format!("pp.start_date <= {start_ph}::date"));
                            let finish_ph = next_ph(&mut binds, SqlBind::Text(date.clone()));
                            phase_conditions.push(format!("pp.finish_date >= {finish_ph}::date"));
                        }
                        ProjectPhaseCondition::Between { start, end } => {
                            if let Some(start) = start {
                                let ph = next_ph(&mut binds, SqlBind::Text(start.clone()));
                                phase_conditions.push(format!("pp.start_date >= {ph}::date"));
                            }
                            if let Some(end) = end {
                                let ph = next_ph(&mut binds, SqlBind::Text(end.clone()));
                                phase_conditions.push(format!("pp.finish_date <= {ph}::date"));
                            }
                        }
                        ProjectPhaseCondition::None => {
                            phase_conditions.push("pp.start_date IS NULL".to_string());
                            phase_conditions.push("pp.finish_date IS NULL".to_string());
                        }
                        ProjectPhaseCondition::Today => {
                            phase_conditions.push("pp.start_date <= CURRENT_DATE".to_string());
                            phase_conditions.push("pp.finish_date >= CURRENT_DATE".to_string());
                        }
                        ProjectPhaseCondition::ThisWeek => {
                            phase_conditions.push("pp.start_date IS NOT NULL".to_string());
                            phase_conditions.push("pp.finish_date IS NOT NULL".to_string());
                            phase_conditions.push(
                                "pp.start_date <= (date_trunc('week', CURRENT_DATE)::date + 6)"
                                    .to_string(),
                            );
                            phase_conditions.push(
                                "pp.finish_date >= date_trunc('week', CURRENT_DATE)::date"
                                    .to_string(),
                            );
                        }
                    }
                    conditions.push(format!(
                        "EXISTS (SELECT 1 FROM project_phases pp WHERE {})",
                        phase_conditions.join(" AND ")
                    ));
                }
                ProjectListFilter::ProjectPhaseGate {
                    definition_id,
                    gate,
                    condition,
                } => {
                    let permission_clause = project_permission_visibility_clause(
                        &mut binds,
                        viewer,
                        "view_project_phases",
                    );
                    let column = if *gate == "start" {
                        "start_date"
                    } else {
                        "finish_date"
                    };
                    let flag_column = if *gate == "start" {
                        "start_gate"
                    } else {
                        "finish_gate"
                    };
                    let mut phase_conditions: Vec<String> = vec![
                        "pp.project_id = p.id".to_string(),
                        "pp.active = true".to_string(),
                        permission_clause,
                    ];
                    let def_ph = next_ph(&mut binds, SqlBind::Int(*definition_id));
                    phase_conditions.push(format!("pp.definition_id = {def_ph}"));
                    phase_conditions.push(format!(
                        "EXISTS (SELECT 1 FROM project_phase_definitions d WHERE d.id = pp.definition_id AND d.{flag_column} = true)"
                    ));
                    match condition {
                        ProjectPhaseCondition::OnDate(date) => {
                            let ph = next_ph(&mut binds, SqlBind::Text(date.clone()));
                            phase_conditions.push(format!("pp.{column} = {ph}::date"));
                        }
                        ProjectPhaseCondition::Between { start, end } => {
                            if let Some(start) = start {
                                let ph = next_ph(&mut binds, SqlBind::Text(start.clone()));
                                phase_conditions.push(format!("pp.{column} >= {ph}::date"));
                            }
                            if let Some(end) = end {
                                let ph = next_ph(&mut binds, SqlBind::Text(end.clone()));
                                phase_conditions.push(format!("pp.{column} <= {ph}::date"));
                            }
                        }
                        ProjectPhaseCondition::None => {
                            phase_conditions.push(format!("pp.{column} IS NULL"));
                        }
                        ProjectPhaseCondition::Today => {
                            phase_conditions.push(format!("pp.{column} >= CURRENT_DATE"));
                            phase_conditions.push(format!("pp.{column} <= CURRENT_DATE"));
                        }
                        ProjectPhaseCondition::ThisWeek => {
                            phase_conditions.push(format!(
                                "pp.{column} >= date_trunc('week', CURRENT_DATE)::date"
                            ));
                            phase_conditions.push(format!(
                                "pp.{column} <= (date_trunc('week', CURRENT_DATE)::date + 6)"
                            ));
                        }
                    }
                    conditions.push(format!(
                        "EXISTS (SELECT 1 FROM project_phases pp WHERE {})",
                        phase_conditions.join(" AND ")
                    ));
                }
                ProjectListFilter::UserAction {
                    operator,
                    values,
                    actions,
                } => {
                    let capabilities = user_action_capabilities_sql(actions, &mut binds);
                    let viewer_ph = next_ph(&mut binds, SqlBind::Int(viewer.id));
                    match operator {
                        ProjectUserActionOperator::Equals => {
                            if values.is_empty() {
                                conditions.push("1 = 0".to_string());
                            } else {
                                let placeholders: Vec<String> = values
                                    .iter()
                                    .map(|value| next_ph(&mut binds, SqlBind::Text(value.clone())))
                                    .collect();
                                conditions.push(format!(
                                    "p.id IN (SELECT capabilities.context_id FROM {capabilities} WHERE capabilities.action IN ({}) AND capabilities.principal_id = {viewer_ph})",
                                    placeholders.join(", ")
                                ));
                            }
                        }
                        ProjectUserActionOperator::NotEquals => {
                            if values.is_empty() {
                                conditions.push("1 = 1".to_string());
                            } else {
                                let placeholders: Vec<String> = values
                                    .iter()
                                    .map(|value| next_ph(&mut binds, SqlBind::Text(value.clone())))
                                    .collect();
                                conditions.push(format!(
                                    "p.id NOT IN (SELECT capabilities.context_id FROM {capabilities} WHERE capabilities.action IN ({}) AND capabilities.principal_id = {viewer_ph})",
                                    placeholders.join(", ")
                                ));
                            }
                        }
                        ProjectUserActionOperator::EqualsAll => {
                            for value in values {
                                let ph = next_ph(&mut binds, SqlBind::Text(value.clone()));
                                conditions.push(format!(
                                    "p.id IN (SELECT capabilities.context_id FROM {capabilities} WHERE capabilities.action IN ({ph}) AND capabilities.principal_id = {viewer_ph})"
                                ));
                            }
                        }
                    }
                }
                ProjectListFilter::WorkspaceType(workspace_type) => {
                    let ph = next_ph(&mut binds, SqlBind::Text((*workspace_type).to_string()));
                    conditions.push(format!("p.workspace_type = {ph}"));
                }
                ProjectListFilter::TimeEntryAvailable => {
                    let admin_ph = next_ph(&mut binds, SqlBind::Bool(viewer.active_admin()));
                    let anon_ph = next_ph(&mut binds, SqlBind::Bool(viewer.is_anonymous()));
                    let uid_ph = next_ph(&mut binds, SqlBind::Int(viewer.id));
                    conditions.push(format!(
                        "(p.active = true AND EXISTS (SELECT 1 FROM enabled_modules em WHERE em.project_id = p.id AND em.name = 'costs') AND ({admin_ph}::boolean OR ({anon_ph}::boolean AND p.public = true AND ((EXISTS (SELECT 1 FROM work_packages wp WHERE wp.project_id = p.id) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN ('log_own_time', 'edit_own_time_entries') WHERE r.builtin = 2)) OR EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN ('log_time', 'edit_time_entries') WHERE r.builtin = 2))) OR (NOT {admin_ph}::boolean AND NOT {anon_ph}::boolean AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id WHERE m.user_id = {uid_ph} AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL AND rp.permission IN ('log_time', 'edit_time_entries')) OR (p.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = {uid_ph} AND m2.project_id = p.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN ('log_time', 'edit_time_entries') WHERE r.builtin = 1)) OR (EXISTS (SELECT 1 FROM work_packages wp WHERE wp.project_id = p.id) AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id WHERE m.user_id = {uid_ph} AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL AND rp.permission IN ('log_own_time', 'edit_own_time_entries')) OR EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id WHERE m.user_id = {uid_ph} AND m.project_id = p.id AND m.entity_type = 'WorkPackage' AND rp.permission IN ('log_own_time', 'edit_own_time_entries') AND EXISTS (SELECT 1 FROM work_packages wp2 WHERE wp2.id = m.entity_id AND wp2.project_id = p.id))))))))"
                    ));
                }
                ProjectListFilter::AllowedToProjectPermission(permission) => {
                    let (perm, module) = match *permission {
                        "manage_members" => ("manage_members", ""),
                        "manage_versions" => ("manage_versions", ""),
                        "add_work_packages" => ("add_work_packages", "work_package_tracking"),
                        "move_work_packages" => ("move_work_packages", "work_package_tracking"),
                        "add_subprojects" => ("add_subprojects", ""),
                        _ => ("", ""),
                    };
                    if perm.is_empty() {
                        conditions.push("1 = 0".to_string());
                    } else {
                        let admin_ph = next_ph(&mut binds, SqlBind::Bool(viewer.active_admin()));
                        let anon_ph = next_ph(&mut binds, SqlBind::Bool(viewer.is_anonymous()));
                        let uid_ph = next_ph(&mut binds, SqlBind::Int(viewer.id));
                        let module_clause = if module.is_empty() {
                            String::new()
                        } else {
                            format!(
                                "EXISTS (SELECT 1 FROM enabled_modules em WHERE em.project_id = p.id AND em.name = '{module}') AND "
                            )
                        };
                        conditions.push(format!(
                            "(p.active = true AND {module_clause}({admin_ph}::boolean OR ({anon_ph}::boolean AND p.public = true AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = '{perm}' WHERE r.builtin = 2)) OR (NOT {admin_ph}::boolean AND NOT {anon_ph}::boolean AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id WHERE m.user_id = {uid_ph} AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL AND rp.permission = '{perm}') OR (p.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = {uid_ph} AND m2.project_id = p.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = '{perm}' WHERE r.builtin = 1))))))"
                        ));
                    }
                }
                ProjectListFilter::AvailableParent {
                    exclude_id,
                    workspace_types,
                } => {
                    if workspace_types.is_empty() {
                        conditions.push("1 = 0".to_string());
                    } else {
                        let placeholders: Vec<String> = workspace_types
                            .iter()
                            .map(|value| next_ph(&mut binds, SqlBind::Text(value.clone())))
                            .collect();
                        let mut clause =
                            format!("p.workspace_type IN ({})", placeholders.join(", "));
                        if let Some(exclude) = exclude_id {
                            let exclude_ph = next_ph(&mut binds, SqlBind::Int(*exclude));
                            clause.push_str(&format!(
                                " AND p.id NOT IN (WITH RECURSIVE descendants AS (SELECT id FROM projects WHERE id = {exclude_ph} UNION ALL SELECT c.id FROM projects c JOIN descendants d ON c.parent_id = d.id) SELECT id FROM descendants)"
                            ));
                        }
                        conditions.push(format!("({clause})"));
                    }
                }
            }
        }
        let where_sql = conditions.join(" AND ");
        let count_sql = format!("SELECT COUNT(*) FROM projects p WHERE {where_sql}");
        let total = fetch_scalar_i64_bound(&count_sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        if limit <= 0 {
            return Ok((total, Vec::new()));
        }
        let mut select_binds = binds.clone();
        let order_sql = project_order_by_sql(orders, viewer, &mut select_binds);
        let limit_ph = next_ph(&mut select_binds, SqlBind::Int(limit));
        let offset_ph = next_ph(&mut select_binds, SqlBind::Int(offset));
        let sql = format!(
            "SELECT p.id, p.identifier, p.name, p.active, p.public, p.description, p.status_explanation, p.status_code, p.parent_id, to_char(p.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(p.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso, EXISTS (SELECT 1 FROM favorites f WHERE f.user_id = {viewer_ph} AND f.favorited_type = 'Project' AND f.favorited_id = p.id) AS favorited FROM projects p WHERE {where_sql} ORDER BY {order_sql} LIMIT {limit_ph} OFFSET {offset_ph}"
        );
        let rows = fetch_all_bound(&sql, &select_binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let mut records = Vec::with_capacity(rows.len());
        for row in &rows {
            records.push(project_record_from_row(row)?);
        }
        Ok((total, records))
    }

    async fn project_filter_actor_ids(
        &self,
        viewer: &UserRecord,
    ) -> Result<ProjectFilterActorIds, RepoError> {
        let rows = sqlx::query("SELECT id, type FROM users WHERE status <> 5 ORDER BY id")
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?;
        let mut principal_ids = Vec::with_capacity(rows.len());
        let mut visible_user_ids = Vec::new();
        for row in &rows {
            let id: i64 = row.try_get("id").map_err(repo_error)?;
            let kind: Option<String> = row.try_get("type").map_err(repo_error)?;
            principal_ids.push(id);
            if matches!(
                kind.as_deref(),
                Some(
                    "User"
                        | "AnonymousUser"
                        | "DeletedUser"
                        | "ServiceAccount"
                        | "SystemUser"
                        | "Users::InexistentUser"
                )
            ) {
                visible_user_ids.push(id);
            }
        }
        let mut binds: Vec<SqlBind> = Vec::new();
        let viewer_ph = next_ph(&mut binds, SqlBind::Int(viewer.id));
        let admin_ph = next_ph(&mut binds, SqlBind::Bool(viewer.active_admin()));
        let anonymous_ph = next_ph(&mut binds, SqlBind::Bool(viewer.is_anonymous()));
        let visibility_sql = format!(
            "SELECT p.id, p.identifier FROM projects p WHERE ({admin_ph}::boolean OR ({anonymous_ph}::boolean AND p.active = true AND p.public = true AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_project' WHERE r.builtin = 2)) OR (NOT {anonymous_ph}::boolean AND p.active = true AND (p.public = true OR EXISTS (SELECT 1 FROM members m WHERE m.user_id = {viewer_ph} AND m.project_id = p.id)))) ORDER BY p.id"
        );
        let project_rows = fetch_all_bound(&visibility_sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let mut visible_project_ids = Vec::with_capacity(project_rows.len());
        let mut visible_project_identifiers = Vec::with_capacity(project_rows.len());
        for row in &project_rows {
            visible_project_ids.push(row.try_get::<i64, _>("id").map_err(repo_error)?);
            visible_project_identifiers
                .push(row.try_get::<String, _>("identifier").map_err(repo_error)?);
        }
        let phase_rows = sqlx::query(
            "SELECT id, name, start_gate, start_gate_name, finish_gate, finish_gate_name FROM project_phase_definitions ORDER BY position ASC, id DESC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        let mut phase_definitions = Vec::with_capacity(phase_rows.len());
        let mut phase_start_gates = Vec::new();
        let mut phase_finish_gates = Vec::new();
        for row in &phase_rows {
            let id: i64 = row.try_get("id").map_err(repo_error)?;
            let name: String = row.try_get("name").map_err(repo_error)?;
            phase_definitions.push((id, name));
            let start_gate: bool = row.try_get("start_gate").map_err(repo_error)?;
            if start_gate {
                let gate_name: Option<String> =
                    row.try_get("start_gate_name").map_err(repo_error)?;
                phase_start_gates.push((id, gate_name.unwrap_or_default()));
            }
            let finish_gate: bool = row.try_get("finish_gate").map_err(repo_error)?;
            if finish_gate {
                let gate_name: Option<String> =
                    row.try_get("finish_gate_name").map_err(repo_error)?;
                phase_finish_gates.push((id, gate_name.unwrap_or_default()));
            }
        }
        let type_rows = sqlx::query("SELECT id FROM types ORDER BY position ASC, id ASC")
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?;
        let mut type_ids = Vec::with_capacity(type_rows.len());
        for row in &type_rows {
            type_ids.push(row.try_get::<i64, _>("id").map_err(repo_error)?);
        }
        let variant_rows = sqlx::query("SELECT id FROM type_variants ORDER BY id ASC")
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?;
        let mut type_variant_ids = Vec::with_capacity(variant_rows.len());
        for row in &variant_rows {
            type_variant_ids.push(row.try_get::<i64, _>("id").map_err(repo_error)?);
        }
        let attr_rows = sqlx::query(
            "SELECT DISTINCT custom_field_id FROM project_custom_field_project_mappings ORDER BY custom_field_id",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        let mut available_project_attribute_ids = Vec::with_capacity(attr_rows.len());
        for row in &attr_rows {
            available_project_attribute_ids.push(
                row.try_get::<i64, _>("custom_field_id")
                    .map_err(repo_error)?,
            );
        }
        let cf_rows = sqlx::query(
            "SELECT id FROM custom_fields WHERE type = 'WorkPackageCustomField' ORDER BY id",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        let mut work_package_custom_field_ids = Vec::with_capacity(cf_rows.len());
        for row in &cf_rows {
            work_package_custom_field_ids.push(row.try_get::<i64, _>("id").map_err(repo_error)?);
        }
        let specific_rows = sqlx::query(
            "SELECT id FROM custom_fields WHERE type = 'WorkPackageCustomField' AND project_specific_value_restriction IS NOT NULL ORDER BY id",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        let mut project_specific_value_custom_field_ids = Vec::with_capacity(specific_rows.len());
        for row in &specific_rows {
            project_specific_value_custom_field_ids
                .push(row.try_get::<i64, _>("id").map_err(repo_error)?);
        }
        let role_rows = sqlx::query("SELECT id FROM roles ORDER BY id ASC")
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?;
        let mut role_ids = Vec::with_capacity(role_rows.len());
        for row in &role_rows {
            role_ids.push(row.try_get::<i64, _>("id").map_err(repo_error)?);
        }
        Ok(ProjectFilterActorIds {
            principal_ids,
            visible_user_ids,
            visible_project_ids,
            visible_project_identifiers,
            phase_definitions,
            phase_start_gates,
            phase_finish_gates,
            type_ids,
            type_variant_ids,
            viewer_is_admin: viewer.active_admin(),
            available_project_attribute_ids,
            work_package_custom_field_ids,
            project_specific_value_custom_field_ids,
            role_ids,
        })
    }

    async fn list_roles(&self, filters: &RoleFilterSet) -> Result<Vec<RoleView>, RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let mut conditions: Vec<String> = Vec::new();
        if let Some(filter) = &filters.name {
            match filter {
                RoleNameFilter::Contains(value) => {
                    let pattern = format!("%{}%", escape_like(value));
                    let ph = next_ph(&mut binds, SqlBind::Text(pattern));
                    conditions.push(format!("roles.name ILIKE {ph}"));
                }
                RoleNameFilter::NotContains(value) => {
                    let pattern = format!("%{}%", escape_like(value));
                    let ph = next_ph(&mut binds, SqlBind::Text(pattern));
                    conditions.push(format!("roles.name NOT ILIKE {ph}"));
                }
                RoleNameFilter::Equals(values) => {
                    if values.is_empty() {
                        conditions.push("1 = 0".to_string());
                    } else {
                        let placeholders: Vec<String> = values
                            .iter()
                            .map(|value| next_ph(&mut binds, SqlBind::Text(value.clone())))
                            .collect();
                        conditions.push(format!("roles.name IN ({})", placeholders.join(", ")));
                    }
                }
            }
        }
        if let Some(filter) = &filters.type_filter {
            match filter {
                RoleTypeFilter::Equals(true) => {
                    conditions.push("roles.\"type\" = 'GlobalRole'".to_string())
                }
                RoleTypeFilter::Equals(false) => {
                    conditions.push("roles.\"type\" = 'ProjectRole'".to_string())
                }
                RoleTypeFilter::NotEquals(true) => {
                    conditions.push("roles.\"type\" != 'GlobalRole'".to_string())
                }
                RoleTypeFilter::NotEquals(false) => {
                    conditions.push("roles.\"type\" != 'ProjectRole'".to_string())
                }
            }
        }
        if let Some(filter) = &filters.unit {
            match filter {
                RoleUnitFilter::Project => conditions
                    .push("roles.\"type\" = 'ProjectRole' AND roles.builtin = 0".to_string()),
                RoleUnitFilter::ProjectUnfiltered => {
                    conditions.push("roles.\"type\" = 'ProjectRole'".to_string())
                }
                RoleUnitFilter::System => {
                    conditions.push("roles.\"type\" = 'GlobalRole'".to_string())
                }
                RoleUnitFilter::NotProject => {
                    conditions.push("roles.\"type\" != 'ProjectRole'".to_string())
                }
                RoleUnitFilter::NotSystem => {
                    conditions.push("roles.\"type\" != 'GlobalRole'".to_string())
                }
            }
        }
        if let Some(filter) = &filters.grantable {
            match filter {
                RoleGrantableFilter::Equals(true) => {
                    conditions.push("roles.builtin IN (0)".to_string())
                }
                RoleGrantableFilter::Equals(false) => {
                    conditions.push("roles.builtin IN (1, 2)".to_string())
                }
                RoleGrantableFilter::NotEquals(true) => {
                    conditions.push("roles.builtin NOT IN (0)".to_string())
                }
                RoleGrantableFilter::NotEquals(false) => {
                    conditions.push("roles.builtin NOT IN (1, 2)".to_string())
                }
            }
        }
        if let Some(allows) = filters.allows_becoming_assignee {
            if allows {
                conditions.push(
                    "EXISTS (SELECT 1 FROM role_permissions rp WHERE rp.role_id = roles.id AND rp.permission = 'work_package_assigned')"
                        .to_string(),
                );
            } else {
                conditions.push(
                    "EXISTS (SELECT 1 FROM role_permissions rp WHERE rp.role_id = roles.id AND rp.permission <> 'work_package_assigned')"
                        .to_string(),
                );
            }
        }
        let where_sql = if conditions.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", conditions.join(" AND "))
        };
        let sql = format!("SELECT id, name FROM roles{where_sql} ORDER BY id DESC");
        let rows = fetch_all_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        rows.iter()
            .map(|row| {
                Ok(RoleView {
                    id: row.try_get("id").map_err(repo_error)?,
                    name: row.try_get("name").map_err(repo_error)?,
                })
            })
            .collect()
    }

    async fn find_role(&self, id: i64) -> Result<Option<RoleView>, RepoError> {
        let row = sqlx::query("SELECT id, name FROM roles WHERE id = $1 LIMIT 1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        match row {
            None => Ok(None),
            Some(row) => Ok(Some(RoleView {
                id: row.try_get("id").map_err(repo_error)?,
                name: row.try_get("name").map_err(repo_error)?,
            })),
        }
    }

    async fn find_category(&self, id: i64) -> Result<Option<CategoryRecord>, RepoError> {
        let row = sqlx::query(
            "SELECT c.id, c.name, c.project_id, p.name AS project_name, c.assigned_to_id FROM categories c JOIN projects p ON p.id = c.project_id WHERE c.id = $1 LIMIT 1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(repo_error)?;
        match row {
            None => Ok(None),
            Some(row) => Ok(Some(CategoryRecord {
                id: row.try_get("id").map_err(repo_error)?,
                name: row.try_get("name").map_err(repo_error)?,
                project_id: row.try_get("project_id").map_err(repo_error)?,
                project_name: row.try_get("project_name").map_err(repo_error)?,
                assigned_to_id: row.try_get("assigned_to_id").map_err(repo_error)?,
            })),
        }
    }

    async fn list_versions(
        &self,
        viewer: &UserRecord,
        filters: &VersionFilterSet,
        orders: &[ListOrder],
    ) -> Result<Vec<VersionRecord>, RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let visibility = version_visibility_clause(&mut binds, viewer);
        let mut conditions: Vec<String> = vec![visibility];
        if let Some(filter) = &filters.status {
            match filter {
                VersionListFilter::Equals(values) => {
                    if values.is_empty() {
                        conditions.push("1 = 0".to_string());
                    } else {
                        let placeholders: Vec<String> = values
                            .iter()
                            .map(|value| next_ph(&mut binds, SqlBind::Text(value.clone())))
                            .collect();
                        conditions.push(format!("v.status IN ({})", placeholders.join(", ")));
                    }
                }
                VersionListFilter::NotEquals(values) => {
                    if !values.is_empty() {
                        let placeholders: Vec<String> = values
                            .iter()
                            .map(|value| next_ph(&mut binds, SqlBind::Text(value.clone())))
                            .collect();
                        conditions.push(format!("v.status NOT IN ({})", placeholders.join(", ")));
                    }
                }
            }
        }
        if let Some(filter) = &filters.sharing {
            match filter {
                VersionListFilter::Equals(values) => {
                    if values.is_empty() {
                        conditions.push("1 = 0".to_string());
                    } else {
                        let placeholders: Vec<String> = values
                            .iter()
                            .map(|value| next_ph(&mut binds, SqlBind::Text(value.clone())))
                            .collect();
                        conditions.push(format!("v.sharing IN ({})", placeholders.join(", ")));
                    }
                }
                VersionListFilter::NotEquals(values) => {
                    if !values.is_empty() {
                        let placeholders: Vec<String> = values
                            .iter()
                            .map(|value| next_ph(&mut binds, SqlBind::Text(value.clone())))
                            .collect();
                        conditions.push(format!("v.sharing NOT IN ({})", placeholders.join(", ")));
                    }
                }
            }
        }
        if let Some(filter) = &filters.name {
            match filter {
                VersionNameFilter::Equals(values) => {
                    if values.is_empty() {
                        conditions.push("1 = 0".to_string());
                    } else {
                        let placeholders: Vec<String> = values
                            .iter()
                            .map(|value| next_ph(&mut binds, SqlBind::Text(value.to_lowercase())))
                            .collect();
                        conditions.push(format!("LOWER(v.name) IN ({})", placeholders.join(", ")));
                    }
                }
                VersionNameFilter::NotEquals(values) => {
                    if !values.is_empty() {
                        let placeholders: Vec<String> = values
                            .iter()
                            .map(|value| next_ph(&mut binds, SqlBind::Text(value.to_lowercase())))
                            .collect();
                        conditions.push(format!(
                            "LOWER(v.name) NOT IN ({})",
                            placeholders.join(", ")
                        ));
                    }
                }
                VersionNameFilter::Contains(value) => {
                    let pattern = format!("%{}%", value.to_lowercase());
                    let ph = next_ph(&mut binds, SqlBind::Text(pattern));
                    conditions.push(format!("LOWER(v.name) LIKE {ph}"));
                }
                VersionNameFilter::NotContains(value) => {
                    let pattern = format!("%{}%", value.to_lowercase());
                    let ph = next_ph(&mut binds, SqlBind::Text(pattern));
                    conditions.push(format!("LOWER(v.name) NOT LIKE {ph}"));
                }
            }
        }
        let where_sql = conditions.join(" AND ");
        let order_sql = order_by_sql(orders, "v");
        let sql = format!(
            "SELECT v.id, v.project_id, p.name AS project_name, v.name, COALESCE(v.description, '') AS description, to_char(v.start_date, 'YYYY-MM-DD') AS start_date, to_char(v.effective_date, 'YYYY-MM-DD') AS end_date, v.status, v.sharing, to_char(v.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(v.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM versions v JOIN projects p ON p.id = v.project_id WHERE {where_sql} ORDER BY {order_sql}"
        );
        let rows = fetch_all_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        rows.iter().map(version_record_from_row).collect()
    }

    async fn find_visible_version(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<VersionRecord>, RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let visibility = version_visibility_clause(&mut binds, viewer);
        let id_ph = next_ph(&mut binds, SqlBind::Int(id));
        let sql = format!(
            "SELECT v.id, v.project_id, p.name AS project_name, v.name, COALESCE(v.description, '') AS description, to_char(v.start_date, 'YYYY-MM-DD') AS start_date, to_char(v.effective_date, 'YYYY-MM-DD') AS end_date, v.status, v.sharing, to_char(v.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(v.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM versions v JOIN projects p ON p.id = v.project_id WHERE {visibility} AND v.id = {id_ph} LIMIT 1"
        );
        let row = fetch_optional_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        row.as_ref().map(version_record_from_row).transpose()
    }

    async fn user_can_manage_versions_in_any_project(
        &self,
        user: &UserRecord,
    ) -> Result<bool, RepoError> {
        if !user.authorizable() {
            return Ok(false);
        }
        if user.active_admin() {
            let exists = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM projects WHERE active = true)",
            )
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
            return Ok(exists);
        }
        if user.is_anonymous() {
            let exists = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM projects p JOIN roles r ON r.builtin = 2 JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'manage_versions' WHERE p.active = true AND p.public = true)",
            )
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
            return Ok(exists);
        }
        let exists = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM projects p WHERE p.active = true AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission = 'manage_versions' WHERE m.user_id = $1 AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL) OR (p.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = $1 AND m2.project_id = p.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'manage_versions' WHERE r.builtin = 1))))",
        )
        .bind(user.id)
        .fetch_one(&self.pool)
        .await
        .map_err(repo_error)?;
        Ok(exists)
    }

    async fn find_visible_wiki_page(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<WikiPageRecord>, RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let visibility =
            project_permission_visibility_clause(&mut binds, viewer, "view_wiki_pages");
        let id_ph = next_ph(&mut binds, SqlBind::Int(id));
        let sql = format!(
            "SELECT wp.id, wp.title, w.project_id, p.name AS project_name FROM wiki_pages wp JOIN wikis w ON w.id = wp.wiki_id JOIN projects p ON p.id = w.project_id WHERE {visibility} AND wp.id = {id_ph} LIMIT 1"
        );
        let row = fetch_optional_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        row.as_ref().map(wiki_page_record_from_row).transpose()
    }

    async fn count_attachments_for(
        &self,
        container_type: &str,
        container_id: i64,
    ) -> Result<i64, RepoError> {
        let count = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM attachments WHERE container_type = $1 AND container_id = $2",
        )
        .bind(container_type)
        .bind(container_id)
        .fetch_one(&self.pool)
        .await
        .map_err(repo_error)?;
        Ok(count)
    }

    async fn list_news_page(
        &self,
        viewer: &UserRecord,
        filters: &NewsFilterSet,
        orders: &[ListOrder],
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<NewsRecord>), RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let visibility = project_permission_visibility_clause(&mut binds, viewer, "view_news");
        let mut conditions: Vec<String> = vec![visibility];
        if let Some(filter) = &filters.project {
            apply_member_list_filter("n.project_id", filter, &mut conditions, &mut binds);
        }
        let where_sql = conditions.join(" AND ");
        let count_sql = format!(
            "SELECT COUNT(*) FROM news n JOIN projects p ON p.id = n.project_id WHERE {where_sql}"
        );
        let total = fetch_scalar_i64_bound(&count_sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        if limit <= 0 {
            return Ok((total, Vec::new()));
        }
        let order_sql = order_by_sql(orders, "n");
        let mut select_binds = binds.clone();
        let limit_ph = next_ph(&mut select_binds, SqlBind::Int(limit));
        let offset_ph = next_ph(&mut select_binds, SqlBind::Int(offset));
        let sql = format!(
            "SELECT n.id, n.project_id, p.name AS project_name, n.author_id, n.title, n.summary, COALESCE(n.description, '') AS description, to_char(n.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(n.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM news n JOIN projects p ON p.id = n.project_id WHERE {where_sql} ORDER BY {order_sql} LIMIT {limit_ph} OFFSET {offset_ph}"
        );
        let rows = fetch_all_bound(&sql, &select_binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let mut records = Vec::with_capacity(rows.len());
        for row in &rows {
            records.push(news_record_from_row(row)?);
        }
        Ok((total, records))
    }

    async fn find_visible_news(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<NewsRecord>, RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let visibility = project_permission_visibility_clause(&mut binds, viewer, "view_news");
        let id_ph = next_ph(&mut binds, SqlBind::Int(id));
        let sql = format!(
            "SELECT n.id, n.project_id, p.name AS project_name, n.author_id, n.title, n.summary, COALESCE(n.description, '') AS description, to_char(n.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(n.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM news n JOIN projects p ON p.id = n.project_id WHERE {visibility} AND n.id = {id_ph} LIMIT 1"
        );
        let row = fetch_optional_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        row.as_ref().map(news_record_from_row).transpose()
    }

    async fn list_memberships_page(
        &self,
        viewer: &UserRecord,
        filters: &MemberFilterSet,
        orders: &[ListOrder],
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<MembershipRecord>), RepoError> {
        let user_format = filters.user_format.as_str();
        let mut binds: Vec<SqlBind> = Vec::new();
        let visibility = member_visibility_clause(&mut binds, viewer);
        let mut conditions: Vec<String> = vec![
            "m.entity_type IS NULL".to_string(),
            "m.entity_id IS NULL".to_string(),
            visibility,
        ];
        apply_member_filter_set(&self.pool, filters, &mut conditions, &mut binds).await?;
        let needs_principal = member_query_needs_principal(filters, orders);
        let principal_join = if needs_principal {
            " JOIN users pu ON pu.id = m.user_id"
        } else {
            ""
        };
        let where_sql = conditions.join(" AND ");
        let count_sql = format!("SELECT COUNT(*) FROM members m{principal_join} WHERE {where_sql}");
        let total = fetch_scalar_i64_bound(&count_sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        if limit <= 0 {
            return Ok((total, Vec::new()));
        }
        let order_sql = member_order_by_sql(orders, user_format);
        let mut select_binds = binds.clone();
        let limit_ph = next_ph(&mut select_binds, SqlBind::Int(limit));
        let offset_ph = next_ph(&mut select_binds, SqlBind::Int(offset));
        let sql = format!(
            "SELECT m.id, m.project_id, p.name AS project_name, m.user_id, to_char(m.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(m.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM members m{principal_join} LEFT JOIN projects p ON p.id = m.project_id WHERE {where_sql} ORDER BY {order_sql} LIMIT {limit_ph} OFFSET {offset_ph}"
        );
        let rows = fetch_all_bound(&sql, &select_binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let mut records = Vec::with_capacity(rows.len());
        for row in &rows {
            records.push(membership_record_from_row(row)?);
        }
        Ok((total, records))
    }

    async fn membership_filter_principals(
        &self,
        viewer: &UserRecord,
    ) -> Result<(Vec<i64>, bool), RepoError> {
        let type_clause =
            "u.\"type\" NOT IN ('SystemUser', 'AnonymousUser', 'DeletedUser', 'ServiceAccount')";
        let can_view_all = if viewer.active_admin() {
            true
        } else {
            sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM members gm JOIN member_roles gmr ON gmr.member_id = gm.id JOIN role_permissions grp ON grp.role_id = gmr.role_id WHERE gm.user_id = $1 AND gm.project_id IS NULL AND gm.entity_type IS NULL AND gm.entity_id IS NULL AND grp.permission = 'view_all_principals') OR EXISTS (SELECT 1 FROM roles gr JOIN role_permissions grp ON grp.role_id = gr.id WHERE gr.builtin = 8 AND grp.permission = 'view_all_principals')",
            )
            .bind(viewer.id)
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?
        };
        let rows = if can_view_all {
            let sql = format!(
                "SELECT u.id FROM users u WHERE u.status NOT IN (3, 5) AND {type_clause} ORDER BY u.id ASC"
            );
            sqlx::query(&sql)
                .fetch_all(&self.pool)
                .await
                .map_err(repo_error)?
        } else {
            let sql = format!(
                "SELECT DISTINCT u.id FROM users u WHERE u.status NOT IN (3, 5) AND {type_clause} AND (u.id = $1 OR EXISTS (SELECT 1 FROM members m WHERE m.user_id = u.id AND m.project_id IN (SELECT p.id FROM projects p WHERE p.active = true AND (p.public = true OR EXISTS (SELECT 1 FROM members vm WHERE vm.user_id = $1 AND vm.project_id = p.id)))) OR EXISTS (SELECT 1 FROM group_users g1 JOIN group_users g2 ON g2.group_id = g1.group_id WHERE g1.user_id = $1 AND g2.user_id = u.id) OR EXISTS (SELECT 1 FROM group_users gg WHERE gg.user_id = $1 AND gg.group_id = u.id)) ORDER BY u.id ASC"
            );
            sqlx::query(&sql)
                .bind(viewer.id)
                .fetch_all(&self.pool)
                .await
                .map_err(repo_error)?
        };
        let mut ids: Vec<i64> = Vec::with_capacity(rows.len());
        for row in &rows {
            ids.push(row.try_get("id").map_err(repo_error)?);
        }
        let allow_email = if viewer.active_admin() {
            true
        } else {
            sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM members gm JOIN member_roles gmr ON gmr.member_id = gm.id JOIN role_permissions grp ON grp.role_id = gmr.role_id WHERE gm.user_id = $1 AND gm.project_id IS NULL AND gm.entity_type IS NULL AND gm.entity_id IS NULL AND grp.permission = 'view_user_email') OR EXISTS (SELECT 1 FROM roles gr JOIN role_permissions grp ON grp.role_id = gr.id WHERE gr.builtin = 8 AND grp.permission = 'view_user_email')",
            )
            .bind(viewer.id)
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?
        };
        Ok((ids, allow_email))
    }

    async fn find_visible_membership(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<MembershipRecord>, RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let visibility = member_visibility_clause(&mut binds, viewer);
        let id_ph = next_ph(&mut binds, SqlBind::Int(id));
        let sql = format!(
            "SELECT m.id, m.project_id, p.name AS project_name, m.user_id, to_char(m.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(m.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM members m LEFT JOIN projects p ON p.id = m.project_id WHERE m.id = {id_ph} AND {visibility} LIMIT 1"
        );
        let row = fetch_optional_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        row.as_ref().map(membership_record_from_row).transpose()
    }

    async fn list_member_roles(&self, member_id: i64) -> Result<Vec<RoleView>, RepoError> {
        let rows = sqlx::query(
            "SELECT r.id, r.name FROM member_roles mr JOIN roles r ON r.id = mr.role_id WHERE mr.member_id = $1 ORDER BY mr.id ASC",
        )
        .bind(member_id)
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        let mut roles: Vec<RoleView> = Vec::new();
        for row in &rows {
            let role = RoleView {
                id: row.try_get("id").map_err(repo_error)?,
                name: row.try_get("name").map_err(repo_error)?,
            };
            if !roles.iter().any(|existing| existing.id == role.id) {
                roles.push(role);
            }
        }
        Ok(roles)
    }

    async fn user_has_project_permission_in_any_project(
        &self,
        user: &UserRecord,
        permissions: &[&str],
    ) -> Result<bool, RepoError> {
        if !user.authorizable() || permissions.is_empty() {
            return Ok(false);
        }
        if user.active_admin() {
            let exists = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM projects WHERE active = true)",
            )
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
            return Ok(exists);
        }
        let list = permissions
            .iter()
            .map(|permission| format!("'{}'", permission.replace('\'', "''")))
            .collect::<Vec<_>>()
            .join(", ");
        if user.is_anonymous() {
            let sql = format!(
                "SELECT EXISTS (SELECT 1 FROM projects p JOIN roles r ON r.builtin = 2 JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN ({list}) WHERE p.active = true AND p.public = true)"
            );
            let exists = sqlx::query_scalar::<_, bool>(&sql)
                .fetch_one(&self.pool)
                .await
                .map_err(repo_error)?;
            return Ok(exists);
        }
        let sql = format!(
            "SELECT EXISTS (SELECT 1 FROM projects p WHERE p.active = true AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission IN ({list}) WHERE m.user_id = $1 AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL) OR (p.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = $1 AND m2.project_id = p.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN ({list}) WHERE r.builtin = 1))))"
        );
        let exists = sqlx::query_scalar::<_, bool>(&sql)
            .bind(user.id)
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
        Ok(exists)
    }

    async fn user_has_project_module_permission_in_any_project(
        &self,
        user: &UserRecord,
        permissions: &[&str],
        module_name: &str,
    ) -> Result<bool, RepoError> {
        if !user.authorizable() || permissions.is_empty() {
            return Ok(false);
        }
        let list = permissions
            .iter()
            .map(|permission| format!("'{}'", permission.replace('\'', "''")))
            .collect::<Vec<_>>()
            .join(", ");
        if user.active_admin() {
            let exists = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = $1 WHERE p.active = true)",
            )
            .bind(module_name)
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
            return Ok(exists);
        }
        if user.is_anonymous() {
            let sql = format!(
                "SELECT EXISTS (SELECT 1 FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = $1 JOIN roles r ON r.builtin = 2 JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN ({list}) WHERE p.active = true AND p.public = true)"
            );
            let exists = sqlx::query_scalar::<_, bool>(&sql)
                .bind(module_name)
                .fetch_one(&self.pool)
                .await
                .map_err(repo_error)?;
            return Ok(exists);
        }
        let sql = format!(
            "SELECT EXISTS (SELECT 1 FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = $2 WHERE p.active = true AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission IN ({list}) WHERE m.user_id = $1 AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL) OR (p.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = $1 AND m2.project_id = p.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN ({list}) WHERE r.builtin = 1))))"
        );
        let exists = sqlx::query_scalar::<_, bool>(&sql)
            .bind(user.id)
            .bind(module_name)
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
        Ok(exists)
    }

    async fn project_exists(&self, id: i64) -> Result<bool, RepoError> {
        let exists =
            sqlx::query_scalar::<_, bool>("SELECT EXISTS (SELECT 1 FROM projects WHERE id = $1)")
                .bind(id)
                .fetch_one(&self.pool)
                .await
                .map_err(repo_error)?;
        Ok(exists)
    }

    async fn user_has_work_package_permission_in_project(
        &self,
        viewer: &UserRecord,
        project_id: i64,
        permission: &str,
    ) -> Result<bool, RepoError> {
        if !viewer.authorizable() {
            return Ok(false);
        }
        let admin = viewer.active_admin();
        let sql = "SELECT EXISTS (SELECT 1 FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' WHERE p.id = $1 AND p.active = true AND ($2::boolean OR EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission = $3 WHERE m.user_id = $4 AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL) OR EXISTS (SELECT 1 FROM members m2 JOIN member_roles mr2 ON mr2.member_id = m2.id JOIN role_permissions rp2 ON rp2.role_id = mr2.role_id AND rp2.permission = $3 JOIN work_packages wp ON wp.id = m2.entity_id AND wp.project_id = p.id WHERE m2.user_id = $4 AND m2.project_id = p.id AND m2.entity_type = 'WorkPackage')))";
        let exists = sqlx::query_scalar::<_, bool>(sql)
            .bind(project_id)
            .bind(admin)
            .bind(permission)
            .bind(viewer.id)
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
        Ok(exists)
    }

    async fn user_has_work_package_permission_in_any_project(
        &self,
        viewer: &UserRecord,
        permission: &str,
    ) -> Result<bool, RepoError> {
        if !viewer.authorizable() {
            return Ok(false);
        }
        let admin = viewer.active_admin();
        let sql = "SELECT EXISTS (SELECT 1 FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' WHERE p.active = true AND ($1::boolean OR EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission = $2 WHERE m.user_id = $3 AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL) OR EXISTS (SELECT 1 FROM members m2 JOIN member_roles mr2 ON mr2.member_id = m2.id JOIN role_permissions rp2 ON rp2.role_id = mr2.role_id AND rp2.permission = $2 JOIN work_packages wp ON wp.id = m2.entity_id AND wp.project_id = p.id WHERE m2.user_id = $3 AND m2.project_id = p.id AND m2.entity_type = 'WorkPackage')))";
        let exists = sqlx::query_scalar::<_, bool>(sql)
            .bind(admin)
            .bind(permission)
            .bind(viewer.id)
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
        Ok(exists)
    }

    async fn user_has_visible_work_package_in_project(
        &self,
        viewer: &UserRecord,
        project_id: i64,
    ) -> Result<bool, RepoError> {
        if !viewer.authorizable() {
            return Ok(false);
        }
        let mut binds: Vec<SqlBind> = Vec::new();
        let visible = work_package_visible_exists(&mut binds, viewer, "wp.id");
        let pid_ph = next_ph(&mut binds, SqlBind::Int(project_id));
        let sql = format!(
            "SELECT EXISTS (SELECT 1 FROM work_packages wp WHERE wp.project_id = {pid_ph} AND {visible})"
        );
        let mut query = sqlx::query_scalar::<_, bool>(&sql);
        for bind in &binds {
            query = match bind {
                SqlBind::Int(value) => query.bind(*value),
                SqlBind::Bool(value) => query.bind(*value),
                SqlBind::Text(value) => query.bind(value.clone()),
            };
        }
        query.fetch_one(&self.pool).await.map_err(repo_error)
    }

    async fn user_has_work_package_share(
        &self,
        viewer: &UserRecord,
        project_id: Option<i64>,
    ) -> Result<bool, RepoError> {
        if !viewer.authorizable() {
            return Ok(false);
        }
        let exists = match project_id {
            Some(project_id) => sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM members m WHERE m.user_id = $1 AND m.project_id = $2 AND m.entity_type = 'WorkPackage')",
            )
            .bind(viewer.id)
            .bind(project_id)
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?,
            None => sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM members m WHERE m.user_id = $1 AND m.entity_type = 'WorkPackage')",
            )
            .bind(viewer.id)
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?,
        };
        Ok(exists)
    }

    async fn list_visible_grid_ids(&self, viewer: &UserRecord) -> Result<Vec<i64>, RepoError> {
        if !viewer.authorizable() {
            return Ok(Vec::new());
        }
        let rows = sqlx::query("SELECT id, type, user_id, project_id FROM grids ORDER BY id DESC")
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?;
        if viewer.active_admin() {
            return rows
                .iter()
                .map(|row| row.try_get("id").map_err(repo_error))
                .collect();
        }
        let mut permissions_by_project: HashMap<i64, Vec<String>> = HashMap::new();
        let mut visible = Vec::new();
        for row in &rows {
            let id: i64 = row.try_get("id").map_err(repo_error)?;
            let grid_type: Option<String> = row.try_get("type").map_err(repo_error)?;
            let user_id: Option<i64> = row.try_get("user_id").map_err(repo_error)?;
            let project_id: Option<i64> = row.try_get("project_id").map_err(repo_error)?;
            let grid_type = grid_type.as_deref().unwrap_or("");
            let is_visible = match grid_type {
                "Grids::MyPage" => user_id == Some(viewer.id),
                "Grids::Overview" | "Boards::Grid" => match project_id {
                    Some(project_id) => {
                        let permissions =
                            if let Some(cached) = permissions_by_project.get(&project_id) {
                                cached.clone()
                            } else {
                                let loaded = self.project_permissions(viewer, project_id).await?;
                                permissions_by_project.insert(project_id, loaded.clone());
                                loaded
                            };
                        if grid_type == "Grids::Overview" {
                            permissions.iter().any(|item| item == "view_project")
                        } else {
                            permissions.iter().any(|item| {
                                item == "show_board_views" || item == "manage_board_views"
                            })
                        }
                    }
                    None => false,
                },
                _ => false,
            };
            if is_visible {
                visible.push(id);
            }
        }
        Ok(visible)
    }

    async fn list_grid_attachment_ids(&self, grid_id: i64) -> Result<Vec<i64>, RepoError> {
        let rows = sqlx::query(
            "SELECT id FROM attachments WHERE container_type = 'Grids::Grid' AND container_id = $1 ORDER BY id ASC",
        )
        .bind(grid_id)
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        rows.iter()
            .map(|row| row.try_get("id").map_err(repo_error))
            .collect()
    }

    async fn attachment_visible(
        &self,
        viewer: &UserRecord,
        attachment_id: i64,
    ) -> Result<bool, RepoError> {
        if !viewer.authorizable() {
            return Ok(false);
        }
        let row = sqlx::query(
            "SELECT container_type, container_id, author_id FROM attachments WHERE id = $1 LIMIT 1",
        )
        .bind(attachment_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(repo_error)?;
        let Some(row) = row else {
            return Ok(false);
        };
        let container_type: Option<String> = row.try_get("container_type").map_err(repo_error)?;
        let container_id: Option<i64> = row.try_get("container_id").map_err(repo_error)?;
        let author_id: i64 = row.try_get("author_id").map_err(repo_error)?;
        match (container_type.as_deref(), container_id) {
            (Some("Grids::Grid"), Some(grid_id)) => {
                Ok(self.list_visible_grid_ids(viewer).await?.contains(&grid_id))
            }
            (None, _) => Ok(author_id == viewer.id),
            _ => Ok(false),
        }
    }

    async fn work_package_sums(&self, ids: &[i64]) -> Result<WorkPackageAggregate, RepoError> {
        let row = sqlx::query(
            "SELECT SUM(estimated_hours)::float8 AS estimated_hours, SUM(remaining_hours)::float8 AS remaining_hours, SUM(story_points)::bigint AS story_points FROM work_packages WHERE id = ANY($1)",
        )
        .bind(ids)
        .fetch_one(&self.pool)
        .await
        .map_err(repo_error)?;
        Ok(WorkPackageAggregate {
            estimated_hours: row.try_get("estimated_hours").map_err(repo_error)?,
            remaining_hours: row.try_get("remaining_hours").map_err(repo_error)?,
            story_points: row.try_get("story_points").map_err(repo_error)?,
        })
    }

    async fn work_package_group_aggregates(
        &self,
        ids: &[i64],
        group_by: &str,
    ) -> Result<Vec<WorkPackageGroupAggregate>, RepoError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let sql = match group_by {
            "status" => "SELECT wp.status_id AS key_id, s.name AS value, COUNT(*)::bigint AS group_count, SUM(wp.estimated_hours)::float8 AS estimated_hours, SUM(wp.remaining_hours)::float8 AS remaining_hours, SUM(wp.story_points)::bigint AS story_points FROM work_packages wp JOIN statuses s ON s.id = wp.status_id WHERE wp.id = ANY($1) GROUP BY wp.status_id, s.name, s.position, s.id ORDER BY s.position ASC, s.id ASC",
            "assigned_to" => "SELECT wp.assigned_to_id AS key_id, NULL::text AS value, COUNT(*)::bigint AS group_count, SUM(wp.estimated_hours)::float8 AS estimated_hours, SUM(wp.remaining_hours)::float8 AS remaining_hours, SUM(wp.story_points)::bigint AS story_points FROM work_packages wp LEFT JOIN users u ON u.id = wp.assigned_to_id WHERE wp.id = ANY($1) GROUP BY wp.assigned_to_id, u.lastname, u.firstname, u.id ORDER BY u.lastname ASC NULLS LAST, u.firstname ASC NULLS LAST, u.id ASC NULLS LAST",
            "priority" => "SELECT wp.priority_id AS key_id, e.name AS value, COUNT(*)::bigint AS group_count, SUM(wp.estimated_hours)::float8 AS estimated_hours, SUM(wp.remaining_hours)::float8 AS remaining_hours, SUM(wp.story_points)::bigint AS story_points FROM work_packages wp JOIN enumerations e ON e.id = wp.priority_id WHERE wp.id = ANY($1) GROUP BY wp.priority_id, e.name, e.position, e.id ORDER BY e.position DESC, e.id ASC",
            "type" => "SELECT wp.type_id AS key_id, t.name AS value, COUNT(*)::bigint AS group_count, SUM(wp.estimated_hours)::float8 AS estimated_hours, SUM(wp.remaining_hours)::float8 AS remaining_hours, SUM(wp.story_points)::bigint AS story_points FROM work_packages wp JOIN types t ON t.id = wp.type_id WHERE wp.id = ANY($1) GROUP BY wp.type_id, t.name, t.position, t.id ORDER BY t.position ASC, t.id ASC",
            "project" => "SELECT wp.project_id AS key_id, p.name AS value, COUNT(*)::bigint AS group_count, SUM(wp.estimated_hours)::float8 AS estimated_hours, SUM(wp.remaining_hours)::float8 AS remaining_hours, SUM(wp.story_points)::bigint AS story_points FROM work_packages wp JOIN projects p ON p.id = wp.project_id WHERE wp.id = ANY($1) GROUP BY wp.project_id, p.name, p.id ORDER BY LOWER(p.name) ASC, p.id ASC",
            "author" => "SELECT wp.author_id AS key_id, NULL::text AS value, COUNT(*)::bigint AS group_count, SUM(wp.estimated_hours)::float8 AS estimated_hours, SUM(wp.remaining_hours)::float8 AS remaining_hours, SUM(wp.story_points)::bigint AS story_points FROM work_packages wp LEFT JOIN users u ON u.id = wp.author_id WHERE wp.id = ANY($1) GROUP BY wp.author_id, u.lastname, u.firstname, u.id ORDER BY u.lastname ASC NULLS LAST, u.firstname ASC NULLS LAST, u.id ASC NULLS LAST",
            "responsible" => "SELECT wp.responsible_id AS key_id, NULL::text AS value, COUNT(*)::bigint AS group_count, SUM(wp.estimated_hours)::float8 AS estimated_hours, SUM(wp.remaining_hours)::float8 AS remaining_hours, SUM(wp.story_points)::bigint AS story_points FROM work_packages wp LEFT JOIN users u ON u.id = wp.responsible_id WHERE wp.id = ANY($1) GROUP BY wp.responsible_id, u.lastname, u.firstname, u.id ORDER BY u.lastname ASC NULLS LAST, u.firstname ASC NULLS LAST, u.id ASC NULLS LAST",
            "category" => "SELECT wp.category_id AS key_id, c.name AS value, COUNT(*)::bigint AS group_count, SUM(wp.estimated_hours)::float8 AS estimated_hours, SUM(wp.remaining_hours)::float8 AS remaining_hours, SUM(wp.story_points)::bigint AS story_points FROM work_packages wp LEFT JOIN categories c ON c.id = wp.category_id WHERE wp.id = ANY($1) GROUP BY wp.category_id, c.name, c.id ORDER BY LOWER(c.name) ASC NULLS LAST, c.id ASC NULLS LAST",
            "target_versions" => "WITH wp_keys AS (SELECT wp.id AS wp_id, wp.estimated_hours, wp.remaining_hours, wp.story_points, (SELECT STRING_AGG(wpv.version_id::text, '.' ORDER BY LOWER(v.name), wpv.version_id) FROM work_package_versions wpv JOIN versions v ON v.id = wpv.version_id WHERE wpv.work_package_id = wp.id AND wpv.kind = 'target') AS group_key FROM work_packages wp WHERE wp.id = ANY($1)) SELECT NULL::bigint AS key_id, group_key AS value, COUNT(*)::bigint AS group_count, SUM(estimated_hours)::float8 AS estimated_hours, SUM(remaining_hours)::float8 AS remaining_hours, SUM(story_points)::bigint AS story_points FROM wp_keys GROUP BY group_key",
            "observed_in_versions" => "WITH wp_keys AS (SELECT wp.id AS wp_id, wp.estimated_hours, wp.remaining_hours, wp.story_points, (SELECT STRING_AGG(wpv.version_id::text, '.' ORDER BY LOWER(v.name), wpv.version_id) FROM work_package_versions wpv JOIN versions v ON v.id = wpv.version_id WHERE wpv.work_package_id = wp.id AND wpv.kind = 'observed_in') AS group_key FROM work_packages wp WHERE wp.id = ANY($1)) SELECT NULL::bigint AS key_id, group_key AS value, COUNT(*)::bigint AS group_count, SUM(estimated_hours)::float8 AS estimated_hours, SUM(remaining_hours)::float8 AS remaining_hours, SUM(story_points)::bigint AS story_points FROM wp_keys GROUP BY group_key",
            "labels" => "WITH wp_keys AS (SELECT wp.id AS wp_id, wp.estimated_hours, wp.remaining_hours, wp.story_points, (SELECT STRING_AGG(l.id::text, '.' ORDER BY LOWER(l.name), l.id) FROM labelings lg JOIN labels l ON l.id = lg.label_id WHERE lg.labelable_id = wp.id AND lg.labelable_type = 'WorkPackage') AS group_key FROM work_packages wp WHERE wp.id = ANY($1)) SELECT NULL::bigint AS key_id, group_key AS value, COUNT(*)::bigint AS group_count, SUM(estimated_hours)::float8 AS estimated_hours, SUM(remaining_hours)::float8 AS remaining_hours, SUM(story_points)::bigint AS story_points FROM wp_keys GROUP BY group_key",
            "done_ratio" => "SELECT CAST(wp.done_ratio AS bigint) AS key_id, CAST(wp.done_ratio AS text) AS value, COUNT(*)::bigint AS group_count, SUM(wp.estimated_hours)::float8 AS estimated_hours, SUM(wp.remaining_hours)::float8 AS remaining_hours, SUM(wp.story_points)::bigint AS story_points FROM work_packages wp WHERE wp.id = ANY($1) GROUP BY wp.done_ratio ORDER BY wp.done_ratio ASC NULLS LAST",
            _ => return Ok(Vec::new()),
        };
        let rows = sqlx::query(sql)
            .bind(ids)
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?;
        rows.iter()
            .map(|row| {
                Ok(WorkPackageGroupAggregate {
                    key_id: row.try_get("key_id").map_err(repo_error)?,
                    value: row.try_get("value").map_err(repo_error)?,
                    count: row.try_get("group_count").map_err(repo_error)?,
                    estimated_hours: row.try_get("estimated_hours").map_err(repo_error)?,
                    remaining_hours: row.try_get("remaining_hours").map_err(repo_error)?,
                    story_points: row.try_get("story_points").map_err(repo_error)?,
                })
            })
            .collect()
    }

    async fn cost_currency_settings(&self) -> Result<(String, String), RepoError> {
        let rows = sqlx::query(
            "SELECT name, value FROM settings WHERE name IN ('costs_currency_format', 'costs_currency')",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        let mut format = "%n %u".to_string();
        let mut unit = "€".to_string();
        for row in &rows {
            let name: String = row.try_get("name").map_err(repo_error)?;
            let value: Option<String> = row.try_get("value").map_err(repo_error)?;
            if let Some(value) = value {
                if name == "costs_currency_format" && !value.is_empty() {
                    format = value;
                } else if name == "costs_currency" && !value.is_empty() {
                    unit = value;
                }
            }
        }
        Ok((format, unit))
    }

    async fn list_visible_subproject_ids(
        &self,
        viewer: &UserRecord,
        project_id: i64,
    ) -> Result<Vec<i64>, RepoError> {
        let sql = "SELECT p.id FROM projects p JOIN projects parent ON parent.id = $2 WHERE p.active = true AND p.id <> parent.id AND p.lft > parent.lft AND p.rgt < parent.rgt AND ($3::boolean OR p.public = true OR EXISTS (SELECT 1 FROM members m WHERE m.user_id = $1 AND m.project_id = p.id)) ORDER BY p.id";
        let rows = sqlx::query(sql)
            .bind(viewer.id)
            .bind(project_id)
            .bind(viewer.active_admin())
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?;
        let mut ids = Vec::with_capacity(rows.len());
        for row in &rows {
            ids.push(row.try_get("id").map_err(repo_error)?);
        }
        Ok(ids)
    }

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
    ) -> Result<Vec<i64>, RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let visibility = work_package_visible_exists(&mut binds, viewer, "wp.id");
        let mut conditions: Vec<String> = vec![visibility];
        let needs_qid =
            filters.manual_sort_ow || sorts.iter().any(|(column, _)| column == "manual_sorting");
        let qid_ph = if needs_qid {
            Some(next_ph(&mut binds, SqlBind::Int(query_id)))
        } else {
            None
        };
        let mut with_clause = String::new();
        if let Some(project_id) = project_id {
            let project_ph = next_ph(&mut binds, SqlBind::Int(project_id));
            if include_subprojects {
                with_clause = format!(
                    "WITH RECURSIVE project_scope(id) AS (SELECT id FROM projects WHERE id = {project_ph} UNION ALL SELECT c.id FROM projects c JOIN project_scope ps ON c.parent_id = ps.id) "
                );
                conditions.push("wp.project_id IN (SELECT id FROM project_scope)".to_string());
            } else {
                conditions.push(format!("wp.project_id = {project_ph}"));
            }
        }
        if let Some(subproject) = &filters.subproject_filter {
            match subproject.mode {
                SubprojectFilterMode::Any => {
                    let parent_ph = next_ph(&mut binds, SqlBind::Int(subproject.project_id));
                    conditions.push(format!(
                        "wp.project_id IN (SELECT p.id FROM projects p, projects parent WHERE parent.id = {parent_ph} AND p.active = true AND p.lft >= parent.lft AND p.rgt <= parent.rgt)"
                    ));
                }
                SubprojectFilterMode::None => {
                    let parent_ph = next_ph(&mut binds, SqlBind::Int(subproject.project_id));
                    conditions.push(format!("wp.project_id = {parent_ph}"));
                }
                SubprojectFilterMode::Equals => {
                    let mut ids = vec![subproject.project_id];
                    ids.extend_from_slice(&subproject.values);
                    let placeholders = int_in_clause_i64(&ids, &mut binds);
                    conditions.push(format!("wp.project_id IN ({placeholders})"));
                }
                SubprojectFilterMode::NotEquals => {
                    let parent_ph = next_ph(&mut binds, SqlBind::Int(subproject.project_id));
                    if subproject.values.is_empty() {
                        conditions.push(format!(
                            "wp.project_id IN (SELECT p.id FROM projects p, projects parent WHERE parent.id = {parent_ph} AND p.active = true AND p.lft >= parent.lft AND p.rgt <= parent.rgt)"
                        ));
                    } else {
                        let excluded = int_in_clause_i64(&subproject.values, &mut binds);
                        conditions.push(format!(
                            "wp.project_id IN (SELECT p.id FROM projects p, projects parent WHERE parent.id = {parent_ph} AND p.active = true AND p.lft >= parent.lft AND p.rgt <= parent.rgt AND p.id NOT IN ({excluded}))"
                        ));
                    }
                }
            }
        }
        if let Some(only_subproject_ids) = &filters.only_subproject_ids {
            if only_subproject_ids.is_empty() {
                conditions.push("1 = 0".to_string());
            } else {
                let placeholders = int_in_clause_i64(only_subproject_ids, &mut binds);
                conditions.push(format!("wp.project_id IN ({placeholders})"));
            }
        }
        if filters.project_phase_definition_any {
            conditions.push("wp.project_phase_definition_id IS NOT NULL".to_string());
        }
        if filters.project_phase_definition_none {
            conditions.push("wp.project_phase_definition_id IS NULL".to_string());
        }
        if !filters.project_phase_definition_ids.is_empty() {
            let placeholders = int_in_clause_i64(&filters.project_phase_definition_ids, &mut binds);
            conditions.push(format!(
                "wp.project_phase_definition_id IN ({placeholders})"
            ));
        }
        if !filters.project_phase_definition_not_ids.is_empty() {
            let placeholders =
                int_in_clause_i64(&filters.project_phase_definition_not_ids, &mut binds);
            conditions.push(format!(
                "(wp.project_phase_definition_id IS NULL OR wp.project_phase_definition_id NOT IN ({placeholders}))"
            ));
        }
        if filters.impossible {
            conditions.push("1 = 0".to_string());
        }
        if filters.status_open {
            conditions.push(
                "wp.status_id IN (SELECT id FROM statuses WHERE category IS DISTINCT FROM 'closed')"
                    .to_string(),
            );
        }
        if filters.status_to_do {
            conditions.push(
                "wp.status_id IN (SELECT id FROM statuses WHERE category = 'to_do')".to_string(),
            );
        }
        if filters.status_in_progress {
            conditions.push(
                "wp.status_id IN (SELECT id FROM statuses WHERE category = 'in_progress')"
                    .to_string(),
            );
        }
        if filters.status_closed {
            conditions.push(
                "wp.status_id IN (SELECT id FROM statuses WHERE category = 'closed')".to_string(),
            );
        }
        if filters.status_any {
            conditions.push("wp.status_id IS NOT NULL".to_string());
        }
        push_nullable_id_conditions(
            &mut conditions,
            &mut binds,
            "wp.status_id",
            &filters.status_ids,
            filters.status_in_null,
            &filters.status_not_ids,
            false,
            false,
        );
        push_nullable_id_conditions(
            &mut conditions,
            &mut binds,
            "wp.type_id",
            &filters.type_ids,
            filters.type_in_null,
            &filters.type_not_ids,
            false,
            false,
        );
        push_nullable_id_conditions(
            &mut conditions,
            &mut binds,
            "wp.assigned_to_id",
            &filters.assignee_ids,
            filters.assignee_in_null,
            &filters.assignee_not_ids,
            filters.assignee_any,
            filters.assignee_none,
        );
        push_nullable_id_conditions(
            &mut conditions,
            &mut binds,
            "wp.responsible_id",
            &filters.responsible_ids,
            filters.responsible_in_null,
            &filters.responsible_not_ids,
            filters.responsible_any,
            filters.responsible_none,
        );
        push_nullable_id_conditions(
            &mut conditions,
            &mut binds,
            "wp.category_id",
            &filters.category_ids,
            filters.category_in_null,
            &filters.category_not_ids,
            filters.category_any,
            filters.category_none,
        );
        push_numeric_condition(
            &mut conditions,
            &mut binds,
            "wp.done_ratio",
            &filters.percentage_done_filter,
        );
        if let Some(condition) = filters.estimated_hours_filter.as_ref() {
            if matches!(condition, NumericFilterCondition::None) {
                conditions
                    .push("(wp.estimated_hours IS NULL OR wp.estimated_hours = 0)".to_string());
            } else {
                push_numeric_condition(
                    &mut conditions,
                    &mut binds,
                    "wp.estimated_hours",
                    &filters.estimated_hours_filter,
                );
            }
        }
        if let Some(condition) = filters.duration_filter.as_ref() {
            if matches!(condition, NumericFilterCondition::None) {
                conditions.push(
                    "(wp.duration IS NULL OR wp.duration = 0 OR EXISTS (SELECT 1 FROM types dt WHERE dt.id = wp.type_id AND dt.is_milestone = true))"
                        .to_string(),
                );
            } else {
                push_numeric_condition(
                    &mut conditions,
                    &mut binds,
                    "wp.duration",
                    &filters.duration_filter,
                );
                conditions.push(
                    "EXISTS (SELECT 1 FROM types dt WHERE dt.id = wp.type_id AND dt.is_milestone = false)"
                        .to_string(),
                );
            }
        }
        if let Some(is_milestone) = filters.is_milestone {
            if is_milestone {
                conditions.push(
                    "wp.type_id IN (SELECT id FROM types WHERE is_milestone = true)".to_string(),
                );
            } else {
                conditions.push(
                    "wp.type_id NOT IN (SELECT id FROM types WHERE is_milestone = true)"
                        .to_string(),
                );
            }
        }
        push_nullable_id_conditions(
            &mut conditions,
            &mut binds,
            "wp.parent_id",
            &filters.parent_ids,
            false,
            &filters.parent_not_ids,
            false,
            false,
        );
        for relation_filter in &filters.relation_filters {
            push_relation_filter_condition(&mut conditions, &mut binds, relation_filter);
        }
        if !filters.ancestor_ids.is_empty() {
            let ancestors = int_in_clause_i64(&filters.ancestor_ids, &mut binds);
            let excluded = int_in_clause_i64(&filters.ancestor_ids, &mut binds);
            conditions.push(format!(
                "wp.id IN (SELECT descendant_id FROM work_package_hierarchies WHERE ancestor_id IN ({ancestors}) AND descendant_id NOT IN ({excluded}))"
            ));
        }
        if !filters.ancestor_not_ids.is_empty() {
            let ancestors = int_in_clause_i64(&filters.ancestor_not_ids, &mut binds);
            let excluded = int_in_clause_i64(&filters.ancestor_not_ids, &mut binds);
            conditions.push(format!(
                "wp.id NOT IN (SELECT descendant_id FROM work_package_hierarchies WHERE ancestor_id IN ({ancestors}) AND descendant_id NOT IN ({excluded}))"
            ));
        }
        if let Some(users) = &filters.group_assignee_in {
            if users.is_empty() {
                conditions.push("1 = 0".to_string());
            } else {
                conditions.push(format!(
                    "wp.assigned_to_id IN ({})",
                    int_in_clause_i64(users, &mut binds)
                ));
            }
        }
        if let Some(users) = &filters.group_assignee_not_in {
            if users.is_empty() {
                conditions.push("1 = 1".to_string());
            } else {
                conditions.push(format!(
                    "(wp.assigned_to_id IS NULL OR wp.assigned_to_id NOT IN ({}))",
                    int_in_clause_i64(users, &mut binds)
                ));
            }
        }
        if let Some(users) = &filters.role_assignee_in {
            if users.is_empty() {
                conditions.push("1 = 0".to_string());
            } else {
                conditions.push(format!(
                    "wp.assigned_to_id IN ({})",
                    int_in_clause_i64(users, &mut binds)
                ));
            }
        }
        if let Some(users) = &filters.role_assignee_not_in {
            if users.is_empty() {
                conditions.push("1 = 1".to_string());
            } else {
                conditions.push(format!(
                    "(wp.assigned_to_id IS NULL OR wp.assigned_to_id NOT IN ({}))",
                    int_in_clause_i64(users, &mut binds)
                ));
            }
        }
        if !filters.label_ids.is_empty() {
            conditions.push(format!(
                "wp.id IN (SELECT labelable_id FROM labelings WHERE labelable_type = 'WorkPackage' AND label_id IN ({}))",
                int_in_clause_i64(&filters.label_ids, &mut binds)
            ));
        }
        if !filters.label_not_ids.is_empty() {
            conditions.push(format!(
                "wp.id NOT IN (SELECT labelable_id FROM labelings WHERE labelable_type = 'WorkPackage' AND label_id IN ({}))",
                int_in_clause_i64(&filters.label_not_ids, &mut binds)
            ));
        }
        if filters.label_any {
            conditions.push(
                "wp.id IN (SELECT labelable_id FROM labelings WHERE labelable_type = 'WorkPackage')"
                    .to_string(),
            );
        }
        if filters.label_none {
            conditions.push(
                "wp.id NOT IN (SELECT labelable_id FROM labelings WHERE labelable_type = 'WorkPackage')"
                    .to_string(),
            );
        }
        if let Some(from) = filters.dates_interval_from.as_deref() {
            let from_ph = next_ph(&mut binds, SqlBind::Text(from.to_string()));
            let mut parts: Vec<String> = Vec::new();
            parts.push(format!(
                "(wp.start_date <= {from_ph}::date AND wp.due_date > {from_ph}::date)"
            ));
            if let Some(to) = filters.dates_interval_to.as_deref() {
                let to_ph = next_ph(&mut binds, SqlBind::Text(to.to_string()));
                parts.push(format!(
                    "(wp.start_date >= {from_ph}::date AND wp.start_date <= {to_ph}::date)"
                ));
                parts.push(format!(
                    "(wp.due_date >= {from_ph}::date AND wp.due_date <= {to_ph}::date)"
                ));
            } else {
                parts.push(format!("wp.start_date >= {from_ph}::date"));
                parts.push(format!("wp.due_date >= {from_ph}::date"));
            }
            conditions.push(format!("({})", parts.join(" OR ")));
        }
        if let Some(users) = &filters.assignee_or_group_in {
            if users.is_empty() {
                conditions.push("1 = 0".to_string());
            } else {
                conditions.push(format!(
                    "wp.assigned_to_id IN ({})",
                    int_in_clause_i64(users, &mut binds)
                ));
            }
        }
        if let Some(users) = &filters.assignee_or_group_not_in {
            if users.is_empty() {
                conditions.push("1 = 1".to_string());
            } else {
                conditions.push(format!(
                    "(wp.assigned_to_id IS NULL OR wp.assigned_to_id NOT IN ({}))",
                    int_in_clause_i64(users, &mut binds)
                ));
            }
        }
        if let Some(filtering_for_true) = filters.shared_with_me {
            let viewer_ph = next_ph(&mut binds, SqlBind::Int(viewer.id));
            let subquery = format!(
                "SELECT entity_id FROM members WHERE entity_type = 'WorkPackage' AND user_id = {viewer_ph}"
            );
            if filtering_for_true {
                conditions.push(format!("wp.id IN ({subquery})"));
            } else {
                conditions.push(format!("wp.id NOT IN ({subquery})"));
            }
        }
        if let Some(project_ids) = &filters.shared_with_user_scope_project_ids {
            if project_ids.is_empty() {
                conditions.push("1 = 0".to_string());
            } else {
                conditions.push(format!(
                    "wp.project_id IN ({})",
                    int_in_clause_i64(project_ids, &mut binds)
                ));
            }
        }
        if let Some(user_ids) = &filters.shared_with_user_any {
            if user_ids.is_empty() {
                conditions.push("1 = 0".to_string());
            } else {
                conditions.push(format!(
                    "wp.id IN (SELECT entity_id FROM members WHERE entity_type = 'WorkPackage' AND user_id IN ({}))",
                    int_in_clause_i64(user_ids, &mut binds)
                ));
            }
        }
        if !filters.shared_with_user_all.is_empty() {
            for user_id in &filters.shared_with_user_all {
                let ph = next_ph(&mut binds, SqlBind::Int(*user_id));
                conditions.push(format!(
                    "EXISTS (SELECT 1 FROM members sm WHERE sm.entity_type = 'WorkPackage' AND sm.entity_id = wp.id AND sm.user_id = {ph})"
                ));
            }
        }
        if filters.shared_with_user_any_share {
            conditions.push(
                "EXISTS (SELECT 1 FROM members sm WHERE sm.entity_type = 'WorkPackage' AND sm.entity_id = wp.id)"
                    .to_string(),
            );
        }
        if let Some(subject_or) = &filters.subject_or {
            let mut parts: Vec<String> = Vec::new();
            let tokens = token_like_clauses("wp.subject", &subject_or.text, &mut binds);
            if !tokens.is_empty() {
                parts.push(tokens.join(" AND "));
            }
            if !subject_or.ids.is_empty() {
                parts.push(format!(
                    "wp.id IN ({})",
                    int_in_clause_i64(&subject_or.ids, &mut binds)
                ));
            }
            if parts.is_empty() {
                conditions.push("1 = 0".to_string());
            } else if parts.len() == 1 {
                conditions.push(parts.remove(0));
            } else {
                conditions.push(format!("({})", parts.join(" OR ")));
            }
        }
        if let Some(filter) = &filters.comment_filter {
            let (value, negated) = match filter {
                TextFilterCondition::Contains(value) => (value, false),
                TextFilterCondition::NotContains(value) => (value, true),
            };
            let tokens = token_like_clauses("j.notes", value, &mut binds);
            if tokens.is_empty() {
                conditions.push(if negated { "1 = 1" } else { "1 = 0" }.to_string());
            } else {
                let subquery = format!(
                    "SELECT 1 FROM journals j WHERE j.journable_id = wp.id AND j.journable_type = 'WorkPackage' AND j.restricted = false AND {}",
                    tokens.join(" AND ")
                );
                if negated {
                    conditions.push(format!("NOT EXISTS ({subquery})"));
                } else {
                    conditions.push(format!("EXISTS ({subquery})"));
                }
            }
        }
        if let Some(search) = &filters.search_filter {
            let subject_tokens = token_like_clauses("wp.subject", search, &mut binds);
            let description_tokens =
                token_like_clauses("COALESCE(wp.description, '')", search, &mut binds);
            let note_tokens = token_like_clauses("j.notes", search, &mut binds);
            let mut parts: Vec<String> = Vec::new();
            if !subject_tokens.is_empty() {
                parts.push(format!("({})", subject_tokens.join(" AND ")));
            }
            if !description_tokens.is_empty() {
                parts.push(format!("({})", description_tokens.join(" AND ")));
            }
            if !note_tokens.is_empty() {
                parts.push(format!(
                    "EXISTS (SELECT 1 FROM journals j WHERE j.journable_id = wp.id AND j.journable_type = 'WorkPackage' AND j.restricted = false AND {})",
                    note_tokens.join(" AND ")
                ));
            }
            if parts.is_empty() {
                conditions.push("1 = 0".to_string());
            } else {
                conditions.push(format!("({})", parts.join(" OR ")));
            }
        }
        if let Some(filter) = &filters.attachment_file_name_filter {
            let (value, negated) = match filter {
                TextFilterCondition::Contains(value) => (value, false),
                TextFilterCondition::NotContains(value) => (value, true),
            };
            let tokens = token_like_clauses("a.filename", value, &mut binds);
            if tokens.is_empty() {
                conditions.push(if negated { "1 = 1" } else { "1 = 0" }.to_string());
            } else {
                let subquery = format!(
                    "SELECT 1 FROM attachments a WHERE a.container_type = 'WorkPackage' AND a.container_id = wp.id AND {}",
                    tokens.join(" AND ")
                );
                if negated {
                    conditions.push(format!("NOT EXISTS ({subquery})"));
                } else {
                    conditions.push(format!("EXISTS ({subquery})"));
                }
            }
        }
        if let Some(filter) = &filters.attachment_content_filter {
            let (value, negated) = match filter {
                TextFilterCondition::Contains(value) => (value, false),
                TextFilterCondition::NotContains(value) => (value, true),
            };
            let tokens = token_like_clauses("COALESCE(a.fulltext, '')", value, &mut binds);
            if tokens.is_empty() {
                conditions.push(if negated { "1 = 1" } else { "1 = 0" }.to_string());
            } else {
                let subquery = format!(
                    "SELECT 1 FROM attachments a WHERE a.container_type = 'WorkPackage' AND a.container_id = wp.id AND {}",
                    tokens.join(" AND ")
                );
                if negated {
                    conditions.push(format!("NOT EXISTS ({subquery})"));
                } else {
                    conditions.push(format!("EXISTS ({subquery})"));
                }
            }
        }
        push_version_condition(
            &mut conditions,
            &mut binds,
            "target",
            &filters.target_version_ids,
            &filters.target_version_not_ids,
            filters.target_version_any,
            filters.target_version_none,
            filters.target_version_status.as_deref(),
        );
        push_version_condition(
            &mut conditions,
            &mut binds,
            "observed_in",
            &filters.observed_in_version_ids,
            &filters.observed_in_version_not_ids,
            filters.observed_in_version_any,
            filters.observed_in_version_none,
            filters.observed_in_version_status.as_deref(),
        );
        if !filters.id_in.is_empty() {
            let placeholders: Vec<String> = filters
                .id_in
                .iter()
                .map(|id| next_ph(&mut binds, SqlBind::Int(*id)))
                .collect();
            conditions.push(format!("wp.id IN ({})", placeholders.join(", ")));
        }
        if !filters.id_not_in.is_empty() {
            let placeholders: Vec<String> = filters
                .id_not_in
                .iter()
                .map(|id| next_ph(&mut binds, SqlBind::Int(*id)))
                .collect();
            conditions.push(format!("wp.id NOT IN ({})", placeholders.join(", ")));
        }
        if !filters.project_in.is_empty() {
            let placeholders: Vec<String> = filters
                .project_in
                .iter()
                .map(|id| next_ph(&mut binds, SqlBind::Int(*id)))
                .collect();
            conditions.push(format!("wp.project_id IN ({})", placeholders.join(", ")));
        }
        if !filters.project_not_in.is_empty() {
            let placeholders: Vec<String> = filters
                .project_not_in
                .iter()
                .map(|id| next_ph(&mut binds, SqlBind::Int(*id)))
                .collect();
            conditions.push(format!(
                "wp.project_id NOT IN ({})",
                placeholders.join(", ")
            ));
        }
        push_nullable_id_conditions(
            &mut conditions,
            &mut binds,
            "wp.priority_id",
            &filters.priority_in,
            filters.priority_in_null,
            &filters.priority_not_in,
            false,
            false,
        );
        push_nullable_id_conditions(
            &mut conditions,
            &mut binds,
            "wp.author_id",
            &filters.author_in,
            filters.author_in_null,
            &filters.author_not_in,
            false,
            false,
        );
        if !filters.watcher_ids.is_empty() {
            let placeholders: Vec<String> = filters
                .watcher_ids
                .iter()
                .map(|id| next_ph(&mut binds, SqlBind::Int(*id)))
                .collect();
            conditions.push(format!(
                "wp.id IN (SELECT watchable_id FROM watchers WHERE watchable_type = 'WorkPackage' AND user_id IN ({}))",
                placeholders.join(", ")
            ));
        }
        if !filters.watcher_not_ids.is_empty() {
            let placeholders: Vec<String> = filters
                .watcher_not_ids
                .iter()
                .map(|id| next_ph(&mut binds, SqlBind::Int(*id)))
                .collect();
            conditions.push(format!(
                "wp.id NOT IN (SELECT watchable_id FROM watchers WHERE watchable_type = 'WorkPackage' AND user_id IN ({}))",
                placeholders.join(", ")
            ));
        }
        for term in &filters.subject_terms {
            let pattern = format!("%{}%", escape_like_term(term));
            let ph = next_ph(&mut binds, SqlBind::Text(pattern));
            conditions.push(format!("wp.subject ILIKE {ph}"));
        }
        for term in &filters.subject_not_terms {
            let pattern = format!("%{}%", escape_like_term(term));
            let ph = next_ph(&mut binds, SqlBind::Text(pattern));
            conditions.push(format!("wp.subject NOT ILIKE {ph}"));
        }
        for term in &filters.description_terms {
            let pattern = format!("%{}%", escape_like_term(term));
            let ph = next_ph(&mut binds, SqlBind::Text(pattern));
            conditions.push(format!("wp.description ILIKE {ph}"));
        }
        for term in &filters.description_not_terms {
            let pattern = format!("%{}%", escape_like_term(term));
            let ph = next_ph(&mut binds, SqlBind::Text(pattern));
            conditions.push(format!("COALESCE(wp.description, '') NOT ILIKE {ph}"));
        }
        if let Some(from) = filters.start_date_from.as_deref() {
            let ph = next_ph(&mut binds, SqlBind::Text(from.to_string()));
            conditions.push(format!("wp.start_date >= {ph}::date"));
        }
        if let Some(to) = filters.start_date_to.as_deref() {
            let ph = next_ph(&mut binds, SqlBind::Text(to.to_string()));
            conditions.push(format!("wp.start_date <= {ph}::date"));
        }
        if filters.start_date_empty {
            conditions.push("wp.start_date IS NULL".to_string());
        }
        if let Some(from) = filters.due_date_from.as_deref() {
            let ph = next_ph(&mut binds, SqlBind::Text(from.to_string()));
            conditions.push(format!("wp.due_date >= {ph}::date"));
        }
        if let Some(to) = filters.due_date_to.as_deref() {
            let ph = next_ph(&mut binds, SqlBind::Text(to.to_string()));
            conditions.push(format!("wp.due_date <= {ph}::date"));
        }
        if filters.due_date_empty {
            conditions.push("wp.due_date IS NULL".to_string());
        }
        if let Some(from) = filters.created_at_from.as_deref() {
            let ph = next_ph(&mut binds, SqlBind::Text(from.to_string()));
            conditions.push(format!(
                "wp.created_at >= (({ph}::date)::timestamp AT TIME ZONE 'UTC')"
            ));
        }
        if let Some(to) = filters.created_at_to.as_deref() {
            let ph = next_ph(&mut binds, SqlBind::Text(to.to_string()));
            if filters.created_at_end_of_day_upper {
                conditions.push(format!(
                    "wp.created_at <= ((({ph}::date)::timestamp AT TIME ZONE 'UTC') + INTERVAL '1 day')"
                ));
            } else {
                conditions.push(format!(
                    "wp.created_at <= (({ph}::date)::timestamp AT TIME ZONE 'UTC')"
                ));
            }
        }
        if let Some(from) = filters.updated_at_from.as_deref() {
            let ph = next_ph(&mut binds, SqlBind::Text(from.to_string()));
            conditions.push(format!(
                "wp.updated_at >= (({ph}::date)::timestamp AT TIME ZONE 'UTC')"
            ));
        }
        if let Some(to) = filters.updated_at_to.as_deref() {
            let ph = next_ph(&mut binds, SqlBind::Text(to.to_string()));
            if filters.updated_at_end_of_day_upper {
                conditions.push(format!(
                    "wp.updated_at <= ((({ph}::date)::timestamp AT TIME ZONE 'UTC') + INTERVAL '1 day')"
                ));
            } else {
                conditions.push(format!(
                    "wp.updated_at <= (({ph}::date)::timestamp AT TIME ZONE 'UTC')"
                ));
            }
        }
        if filters.manual_sort_ow {
            let qid = qid_ph.as_deref().unwrap_or("0");
            conditions.push(format!(
                "wp.id IN (SELECT work_package_id FROM ordered_work_packages WHERE query_id = {qid})"
            ));
        }
        if let Some(wp_id) = filters.relatable_wp_id {
            let id_ph = next_ph(&mut binds, SqlBind::Int(wp_id));
            conditions.push(format!("wp.id <> {id_ph}"));
            conditions.push(format!(
                "wp.id NOT IN (SELECT r.to_id FROM relations r WHERE r.from_id = {id_ph} UNION SELECT r.from_id FROM relations r WHERE r.to_id = {id_ph})"
            ));
            conditions.push(format!(
                "wp.id NOT IN (SELECT w.id FROM work_packages w WHERE w.id = (SELECT parent_id FROM work_packages WHERE id = {id_ph}) OR w.parent_id = {id_ph})"
            ));
        }
        for term in &filters.typeahead_terms {
            let lower = term.to_lowercase();
            let escaped = lower
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            let pattern = format!("%{escaped}%");
            let mut ors: Vec<String> = Vec::new();
            let subject_ph = next_ph(&mut binds, SqlBind::Text(pattern.clone()));
            ors.push(format!("wp.subject ILIKE {subject_ph}"));
            let project_ph = next_ph(&mut binds, SqlBind::Text(pattern.clone()));
            ors.push(format!(
                "EXISTS (SELECT 1 FROM projects p_ta WHERE p_ta.id = wp.project_id AND p_ta.name ILIKE {project_ph})"
            ));
            let type_ph = next_ph(&mut binds, SqlBind::Text(pattern.clone()));
            ors.push(format!(
                "EXISTS (SELECT 1 FROM types t_ta WHERE t_ta.id = wp.type_id AND t_ta.name ILIKE {type_ph})"
            ));
            let status_ph = next_ph(&mut binds, SqlBind::Text(pattern.clone()));
            ors.push(format!(
                "EXISTS (SELECT 1 FROM statuses s_ta WHERE s_ta.id = wp.status_id AND s_ta.name ILIKE {status_ph})"
            ));
            let category = if "to do".contains(&lower) {
                Some("to_do")
            } else if "in progress".contains(&lower) {
                Some("in_progress")
            } else if "closed".contains(&lower) {
                Some("closed")
            } else {
                None
            };
            if let Some(category) = category {
                let category_ph = next_ph(&mut binds, SqlBind::Text(category.to_string()));
                ors.push(format!(
                    "wp.status_id IN (SELECT id FROM statuses WHERE category = {category_ph})"
                ));
            }
            if !lower.is_empty() && lower.chars().all(|ch| ch.is_ascii_digit()) {
                let id_ph = next_ph(&mut binds, SqlBind::Text(pattern));
                ors.push(format!("wp.id::varchar(20) LIKE {id_ph}"));
            }
            conditions.push(format!("({})", ors.join(" OR ")));
        }
        let mut join = String::new();
        let mut needs_status_join = false;
        let mut needs_ordered_join = false;
        let mut order_parts: Vec<String> = Vec::new();
        if let Some(group_by) = filters.group_by.as_deref() {
            match group_by {
                "status" => order_parts.push(
                    "(SELECT gs.position FROM statuses gs WHERE gs.id = wp.status_id) ASC"
                        .to_string(),
                ),
                "assigned_to" | "author" | "responsible" => {
                    let column = match group_by {
                        "author" => "wp.author_id",
                        "responsible" => "wp.responsible_id",
                        _ => "wp.assigned_to_id",
                    };
                    order_parts.push(format!(
                        "(SELECT gu.lastname FROM users gu WHERE gu.id = {column}) ASC NULLS LAST"
                    ));
                    order_parts.push(format!(
                        "(SELECT gu.firstname FROM users gu WHERE gu.id = {column}) ASC NULLS LAST"
                    ));
                    order_parts.push(format!(
                        "(SELECT gu.id FROM users gu WHERE gu.id = {column}) ASC NULLS LAST"
                    ));
                }
                "priority" => order_parts.push(
                    "(SELECT ge.position FROM enumerations ge WHERE ge.id = wp.priority_id) DESC"
                        .to_string(),
                ),
                "type" => order_parts.push(
                    "(SELECT gt.position FROM types gt WHERE gt.id = wp.type_id) ASC".to_string(),
                ),
                "project" => {
                    order_parts.push(
                        "(SELECT LOWER(gp.name) FROM projects gp WHERE gp.id = wp.project_id) ASC"
                            .to_string(),
                    );
                    order_parts.push(
                        "(SELECT gp.id FROM projects gp WHERE gp.id = wp.project_id) ASC"
                            .to_string(),
                    );
                }
                "category" => order_parts.push(
                    "(SELECT LOWER(gc.name) FROM categories gc WHERE gc.id = wp.category_id) ASC NULLS LAST"
                        .to_string(),
                ),
                "target_versions" => order_parts.push(
                    "(SELECT STRING_AGG(LOWER(gv.name), ' ' ORDER BY LOWER(gv.name), gwpv.version_id) FROM work_package_versions gwpv JOIN versions gv ON gv.id = gwpv.version_id WHERE gwpv.work_package_id = wp.id AND gwpv.kind = 'target') ASC NULLS LAST"
                        .to_string(),
                ),
                "observed_in_versions" => order_parts.push(
                    "(SELECT STRING_AGG(LOWER(gv.name), ' ' ORDER BY LOWER(gv.name), gwpv.version_id) FROM work_package_versions gwpv JOIN versions gv ON gv.id = gwpv.version_id WHERE gwpv.work_package_id = wp.id AND gwpv.kind = 'observed_in') ASC NULLS LAST"
                        .to_string(),
                ),
                "labels" => order_parts.push(
                    "(SELECT STRING_AGG(LOWER(gl.name), ' ' ORDER BY LOWER(gl.name), gl.id) FROM labelings glg JOIN labels gl ON gl.id = glg.label_id WHERE glg.labelable_id = wp.id AND glg.labelable_type = 'WorkPackage') ASC NULLS LAST"
                        .to_string(),
                ),
                "done_ratio" => order_parts.push("wp.done_ratio ASC NULLS LAST".to_string()),
                _ => {}
            }
        }
        for (column, direction) in sorts.iter().take(4) {
            let asc = direction != "desc";
            let dir_sql = if asc { "ASC" } else { "DESC" };
            match column.as_str() {
                "id" => order_parts.push(format!("wp.id {dir_sql}")),
                "status" => {
                    needs_status_join = true;
                    order_parts.push(format!("status_sort.position {dir_sql}"));
                }
                "manual_sorting" => {
                    needs_ordered_join = true;
                    order_parts.push(format!("ordered_sort.position {dir_sql} NULLS LAST"));
                }
                "sprint" => order_parts.push(format!("wp.sprint_id {dir_sql}")),
                "position" => order_parts.push(format!("wp.position {dir_sql}")),
                "type" => order_parts.push(format!(
                    "(SELECT gt.position FROM types gt WHERE gt.id = wp.type_id) {dir_sql}"
                )),
                "priority" => order_parts.push(format!(
                    "(SELECT ge.position FROM enumerations ge WHERE ge.id = wp.priority_id) {dir_sql}"
                )),
                "assigned_to" | "author" | "responsible" => {
                    let column = match column.as_str() {
                        "author" => "wp.author_id",
                        "responsible" => "wp.responsible_id",
                        _ => "wp.assigned_to_id",
                    };
                    order_parts.push(format!(
                        "(SELECT LOWER(gu.lastname) FROM users gu WHERE gu.id = {column}) {dir_sql}"
                    ));
                    order_parts.push(format!(
                        "(SELECT LOWER(gu.firstname) FROM users gu WHERE gu.id = {column}) {dir_sql}"
                    ));
                    order_parts.push(format!(
                        "(SELECT gu.id FROM users gu WHERE gu.id = {column}) {dir_sql}"
                    ));
                }
                "project" => order_parts.push(format!(
                    "LOWER((SELECT gp.name FROM projects gp WHERE gp.id = wp.project_id)) {dir_sql}"
                )),
                "category" => order_parts.push(format!(
                    "LOWER((SELECT gc.name FROM categories gc WHERE gc.id = wp.category_id)) {dir_sql}"
                )),
                "subject" => order_parts.push(format!("wp.subject {dir_sql}")),
                "start_date" => order_parts.push(format!("wp.start_date {dir_sql}")),
                "due_date" => order_parts.push(format!("wp.due_date {dir_sql}")),
                "created_at" => order_parts.push(format!("wp.created_at {dir_sql}")),
                "updated_at" => order_parts.push(format!("wp.updated_at {dir_sql}")),
                "duration" => order_parts.push(format!("wp.duration {dir_sql}")),
                "story_points" => order_parts.push(format!("wp.story_points {dir_sql}")),
                "done_ratio" => order_parts.push(format!("wp.done_ratio {dir_sql}")),
                "estimated_hours" => {
                    order_parts.push(format!("wp.estimated_hours {dir_sql}"));
                }
                "remaining_hours" => {
                    order_parts.push(format!("wp.remaining_hours {dir_sql}"));
                }
                "target_versions" => order_parts.push(format!(
                    "(SELECT STRING_AGG(LOWER(gv.name), ' ' ORDER BY LOWER(gv.name), gwpv.version_id) FROM work_package_versions gwpv JOIN versions gv ON gv.id = gwpv.version_id WHERE gwpv.work_package_id = wp.id AND gwpv.kind = 'target') {dir_sql}"
                )),
                "observed_in_versions" => order_parts.push(format!(
                    "(SELECT STRING_AGG(LOWER(gv.name), ' ' ORDER BY LOWER(gv.name), gwpv.version_id) FROM work_package_versions gwpv JOIN versions gv ON gv.id = gwpv.version_id WHERE gwpv.work_package_id = wp.id AND gwpv.kind = 'observed_in') {dir_sql}"
                )),
                "labels" => order_parts.push(format!(
                    "(SELECT STRING_AGG(LOWER(gl.name), ' ' ORDER BY LOWER(gl.name), gl.id) FROM labelings glg JOIN labels gl ON gl.id = glg.label_id WHERE glg.labelable_id = wp.id AND glg.labelable_type = 'WorkPackage') {dir_sql}"
                )),
                _ => order_parts.push("wp.id DESC".to_string()),
            }
        }
        if !sorts.is_empty() && !sorts.iter().any(|(column, _)| column == "id") {
            if let Some((_, direction)) =
                sorts.iter().find(|(column, _)| column == "manual_sorting")
            {
                order_parts.push(format!(
                    "wp.id {}",
                    if direction == "desc" { "DESC" } else { "ASC" }
                ));
            } else {
                order_parts.push("wp.id DESC".to_string());
            }
        }
        if sorts.is_empty() && !order_parts.is_empty() {
            order_parts.push("wp.id DESC".to_string());
        }
        if needs_status_join {
            join.push_str(" JOIN statuses status_sort ON status_sort.id = wp.status_id");
        }
        if needs_ordered_join {
            let qid = qid_ph.as_deref().unwrap_or("0");
            join.push_str(&format!(
                " LEFT JOIN ordered_work_packages ordered_sort ON ordered_sort.work_package_id = wp.id AND ordered_sort.query_id = {qid}"
            ));
        }
        let order = if order_parts.is_empty() {
            "wp.id DESC".to_string()
        } else {
            order_parts.join(", ")
        };
        let limit_clause = match limit {
            Some(limit) => {
                let limit_ph = next_ph(&mut binds, SqlBind::Int(limit));
                format!(" LIMIT {limit_ph}")
            }
            None => String::new(),
        };
        let sql = format!(
            "{with_clause}SELECT wp.id FROM work_packages wp{join} WHERE {} ORDER BY {order}{limit_clause}",
            conditions.join(" AND ")
        );
        let rows = fetch_all_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let mut ids = Vec::with_capacity(rows.len());
        for row in &rows {
            ids.push(row.try_get("id").map_err(repo_error)?);
        }
        Ok(ids)
    }

    async fn list_phase_definitions(&self) -> Result<Vec<PhaseDefinitionView>, RepoError> {
        let rows = sqlx::query(
            "SELECT id, name, start_gate, start_gate_name, finish_gate, finish_gate_name, to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM project_phase_definitions ORDER BY position ASC, id DESC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        rows.iter().map(phase_definition_from_row).collect()
    }

    async fn find_phase_definition(
        &self,
        id: i64,
    ) -> Result<Option<PhaseDefinitionView>, RepoError> {
        let row = sqlx::query(
            "SELECT id, name, start_gate, start_gate_name, finish_gate, finish_gate_name, to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM project_phase_definitions WHERE id = $1 LIMIT 1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(repo_error)?;
        row.as_ref().map(phase_definition_from_row).transpose()
    }

    async fn find_visible_project_phase(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<ProjectPhaseView>, RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let visibility =
            project_permission_visibility_clause(&mut binds, viewer, "view_project_phases");
        let id_ph = next_ph(&mut binds, SqlBind::Int(id));
        let sql = format!(
            "SELECT pp.id, d.name AS name, pp.active, to_char(pp.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(pp.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso, pp.definition_id, d.name AS definition_name, pp.project_id, p.name AS project_name FROM project_phases pp JOIN project_phase_definitions d ON d.id = pp.definition_id JOIN projects p ON p.id = pp.project_id WHERE {visibility} AND pp.active = true AND pp.id = {id_ph} LIMIT 1"
        );
        let row = fetch_optional_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        row.as_ref().map(project_phase_from_row).transpose()
    }

    async fn list_groups_page(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<GroupView>), RepoError> {
        let total =
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM users WHERE \"type\" = 'Group'")
                .fetch_one(&self.pool)
                .await
                .map_err(repo_error)?;
        if limit <= 0 {
            return Ok((total, Vec::new()));
        }
        let rows = sqlx::query(
            "SELECT id, COALESCE(NULLIF(lastname, ''), firstname) AS name, to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM users WHERE \"type\" = 'Group' ORDER BY id DESC LIMIT $1 OFFSET $2",
        )
        .bind(limit)
        .bind(offset)
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        let mut groups = Vec::with_capacity(rows.len());
        for row in &rows {
            groups.push(GroupView {
                id: row.try_get("id").map_err(repo_error)?,
                name: row.try_get("name").map_err(repo_error)?,
                created_at: row.try_get("created_at_iso").map_err(repo_error)?,
                updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
            });
        }
        Ok((total, groups))
    }

    async fn find_group(&self, id: i64) -> Result<Option<GroupView>, RepoError> {
        let row = sqlx::query(
            "SELECT id, COALESCE(NULLIF(lastname, ''), firstname) AS name, to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM users WHERE \"type\" = 'Group' AND id = $1 LIMIT 1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(repo_error)?;
        match row {
            None => Ok(None),
            Some(row) => Ok(Some(GroupView {
                id: row.try_get("id").map_err(repo_error)?,
                name: row.try_get("name").map_err(repo_error)?,
                created_at: row.try_get("created_at_iso").map_err(repo_error)?,
                updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
            })),
        }
    }

    async fn list_placeholder_users_page(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<PlaceholderUserView>), RepoError> {
        let total = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM users WHERE \"type\" = 'PlaceholderUser' AND status <> 5",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(repo_error)?;
        if limit <= 0 {
            return Ok((total, Vec::new()));
        }
        let rows = sqlx::query(
            "SELECT id, COALESCE(NULLIF(lastname, ''), firstname) AS name FROM users WHERE \"type\" = 'PlaceholderUser' AND status <> 5 ORDER BY id DESC LIMIT $1 OFFSET $2",
        )
        .bind(limit)
        .bind(offset)
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        let mut placeholders = Vec::with_capacity(rows.len());
        for row in &rows {
            placeholders.push(PlaceholderUserView {
                id: row.try_get("id").map_err(repo_error)?,
                name: row.try_get("name").map_err(repo_error)?,
            });
        }
        Ok((total, placeholders))
    }

    async fn find_placeholder_user(
        &self,
        id: i64,
    ) -> Result<Option<PlaceholderUserView>, RepoError> {
        let row = sqlx::query(
            "SELECT id, COALESCE(NULLIF(lastname, ''), firstname) AS name FROM users WHERE \"type\" = 'PlaceholderUser' AND status <> 5 AND id = $1 LIMIT 1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(repo_error)?;
        match row {
            None => Ok(None),
            Some(row) => Ok(Some(PlaceholderUserView {
                id: row.try_get("id").map_err(repo_error)?,
                name: row.try_get("name").map_err(repo_error)?,
            })),
        }
    }

    async fn find_visible_work_package(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<WorkPackageRecord>, RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let id_ph = next_ph(&mut binds, SqlBind::Int(id));
        let visible = work_package_visible_exists(&mut binds, viewer, &id_ph);
        let sql = format!("{WORK_PACKAGE_SELECT} WHERE w.id = {id_ph} AND {visible} LIMIT 1");
        let row = fetch_optional_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        row.as_ref().map(work_package_record_from_row).transpose()
    }

    async fn list_visible_work_package_children(
        &self,
        viewer: &UserRecord,
        parent_id: i64,
    ) -> Result<Vec<WorkPackageChild>, RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let parent_ph = next_ph(&mut binds, SqlBind::Int(parent_id));
        let visible = work_package_visible_exists(&mut binds, viewer, "child.id");
        let sql = format!(
            "SELECT child.id, child.subject FROM work_packages child WHERE child.parent_id = {parent_ph} AND {visible} ORDER BY child.ctid ASC"
        );
        let rows = fetch_all_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        rows.iter()
            .map(|row| {
                Ok(WorkPackageChild {
                    id: row.try_get("id").map_err(repo_error)?,
                    subject: row.try_get("subject").map_err(repo_error)?,
                })
            })
            .collect()
    }

    async fn list_visible_work_package_ancestors(
        &self,
        viewer: &UserRecord,
        work_package_id: i64,
    ) -> Result<Vec<WorkPackageChild>, RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let wp_ph = next_ph(&mut binds, SqlBind::Int(work_package_id));
        let visible = work_package_visible_exists(&mut binds, viewer, "anc.id");
        let sql = format!(
            "SELECT anc.id, anc.subject FROM work_package_hierarchies h JOIN work_packages anc ON anc.id = h.ancestor_id WHERE h.descendant_id = {wp_ph} AND h.generations > 0 AND {visible} ORDER BY h.generations DESC, anc.id ASC"
        );
        let rows = fetch_all_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        rows.iter()
            .map(|row| {
                Ok(WorkPackageChild {
                    id: row.try_get("id").map_err(repo_error)?,
                    subject: row.try_get("subject").map_err(repo_error)?,
                })
            })
            .collect()
    }

    async fn list_work_package_watcher_profiles(
        &self,
        work_package_id: i64,
    ) -> Result<Vec<UserProfile>, RepoError> {
        let rows = sqlx::query(
            "SELECT u.id, u.login, u.admin, u.status, u.language, u.firstname, u.lastname, u.mail, u.identity_url, to_char(u.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(u.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM watchers w JOIN users u ON u.id = w.user_id WHERE w.watchable_type = 'WorkPackage' AND w.watchable_id = $1 AND u.status <> 3 ORDER BY u.id ASC",
        )
        .bind(work_package_id)
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        rows.iter().map(user_profile_from_row).collect()
    }

    async fn list_work_package_journals(
        &self,
        work_package_id: i64,
    ) -> Result<Vec<WorkPackageJournalRecord>, RepoError> {
        let sql = format!(
            "{WORK_PACKAGE_JOURNAL_SELECT} WHERE j.journable_type = 'WorkPackage' AND j.journable_id = $1 ORDER BY j.version ASC, j.id ASC"
        );
        let rows = sqlx::query(&sql)
            .bind(work_package_id)
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?;
        rows.iter()
            .map(work_package_journal_record_from_row)
            .collect()
    }

    async fn find_work_package_activity_journal(
        &self,
        journal_id: i64,
    ) -> Result<Option<WorkPackageJournalRecord>, RepoError> {
        let sql = format!(
            "{WORK_PACKAGE_JOURNAL_SELECT} WHERE j.id = $1 AND j.journable_type = 'WorkPackage' LIMIT 1"
        );
        let row = sqlx::query(&sql)
            .bind(journal_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        row.as_ref()
            .map(work_package_journal_record_from_row)
            .transpose()
    }

    async fn find_non_work_package_activity_journal(
        &self,
        journal_id: i64,
    ) -> Result<Option<ActivityJournalTarget>, RepoError> {
        let row = sqlx::query(
            "SELECT CASE j.journable_type WHEN 'Project' THEN j.journable_id WHEN 'News' THEN (SELECT project_id FROM news WHERE id = j.journable_id) WHEN 'WikiPage' THEN (SELECT w.project_id FROM wiki_pages wp JOIN wikis w ON w.id = wp.wiki_id WHERE wp.id = j.journable_id) WHEN 'Meeting' THEN (SELECT project_id FROM meetings WHERE id = j.journable_id) WHEN 'Attachment' THEN (SELECT g.project_id FROM grids g JOIN attachments a ON a.id = j.journable_id WHERE a.container_type = 'Grids::Grid' AND g.id = a.container_id) ELSE NULL END AS project_id FROM journals j WHERE j.id = $1 AND j.journable_type <> 'WorkPackage' LIMIT 1",
        )
        .bind(journal_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(repo_error)?;
        match row {
            None => Ok(None),
            Some(row) => Ok(Some(ActivityJournalTarget {
                project_id: row.try_get("project_id").map_err(repo_error)?,
            })),
        }
    }

    async fn list_journal_label_names(&self, journal_id: i64) -> Result<Vec<String>, RepoError> {
        let rows = sqlx::query(
            "SELECT l.name FROM label_journals lj JOIN labels l ON l.id = lj.label_id WHERE lj.journal_id = $1 ORDER BY lj.label_id ASC",
        )
        .bind(journal_id)
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        rows.iter()
            .map(|row| row.try_get::<String, _>("name").map_err(repo_error))
            .collect()
    }

    async fn find_meeting_cause_info(
        &self,
        meeting_id: i64,
        work_package_id: i64,
    ) -> Result<Option<MeetingCauseRecord>, RepoError> {
        let row = sqlx::query(
            "SELECT m.title, to_char(m.start_time, 'MM/DD/YYYY HH12:MI AM') AS start_time_label, (SELECT mai.id FROM meeting_agenda_items mai WHERE mai.meeting_id = m.id AND mai.work_package_id = $2 ORDER BY mai.id LIMIT 1) AS agenda_item_id FROM meetings m WHERE m.id = $1 LIMIT 1",
        )
        .bind(meeting_id)
        .bind(work_package_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(repo_error)?;
        row.map(|row| {
            Ok(MeetingCauseRecord {
                title: row.try_get("title").map_err(repo_error)?,
                formatted_start_time: row.try_get("start_time_label").map_err(repo_error)?,
                agenda_item_id: row.try_get("agenda_item_id").map_err(repo_error)?,
            })
        })
        .transpose()
    }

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
    ) -> Result<(i64, Vec<UserProfile>), RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let wp_ph = next_ph(&mut binds, SqlBind::Int(work_package_id));
        let proj_ph = next_ph(&mut binds, SqlBind::Int(project_id));
        let allowed = if public {
            format!(
                "(EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission = 'view_work_packages' WHERE m.user_id = u.id AND m.project_id = {proj_ph} AND m.entity_type IS NULL AND m.entity_id IS NULL) OR (NOT EXISTS (SELECT 1 FROM members m0 WHERE m0.user_id = u.id AND m0.project_id = {proj_ph} AND m0.entity_type IS NULL AND m0.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_work_packages' WHERE r.builtin = 1)))"
            )
        } else {
            format!(
                "(EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission = 'view_work_packages' WHERE m.user_id = u.id AND m.project_id = {proj_ph} AND m.entity_type IS NULL AND m.entity_id IS NULL) OR EXISTS (SELECT 1 FROM members m2 JOIN member_roles mr2 ON mr2.member_id = m2.id JOIN role_permissions rp2 ON rp2.role_id = mr2.role_id AND rp2.permission = 'view_work_packages' WHERE m2.user_id = u.id AND m2.project_id = {proj_ph} AND m2.entity_type = 'WorkPackage' AND m2.entity_id = {wp_ph}))"
            )
        };
        let mut conditions = vec![
            "u.\"type\" = 'User'".to_string(),
            "u.status <> 3".to_string(),
            allowed,
            format!(
                "NOT EXISTS (SELECT 1 FROM watchers w WHERE w.watchable_type = 'WorkPackage' AND w.watchable_id = {wp_ph} AND w.user_id = u.id)"
            ),
        ];
        let (block_threshold, block_minutes) = if filters
            .iter()
            .any(|filter| matches!(filter, UserListFilter::BlockedEquals(_)))
        {
            self.brute_force_settings().await?
        } else {
            (0, 0)
        };
        let effective_filters: Vec<UserListFilter> = filters
            .iter()
            .filter(|filter| {
                !matches!(
                    filter,
                    UserListFilter::MemberIn(_)
                        | UserListFilter::MemberNotIn(_)
                        | UserListFilter::MemberAny
                        | UserListFilter::MemberNone
                )
            })
            .cloned()
            .collect();
        apply_user_list_filters(
            &effective_filters,
            user_format,
            block_threshold,
            block_minutes,
            &mut conditions,
            &mut binds,
        );
        let where_sql = conditions.join(" AND ");
        let joins = user_list_join_sql(orders);
        let count_sql = format!("SELECT COUNT(*) FROM users u{joins} WHERE {where_sql}");
        let total = fetch_scalar_i64_bound(&count_sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        if limit <= 0 {
            return Ok((total, Vec::new()));
        }
        let order_sql = user_list_order_sql(orders, user_format);
        let mut select_binds = binds.clone();
        let limit_ph = next_ph(&mut select_binds, SqlBind::Int(limit));
        let offset_ph = next_ph(&mut select_binds, SqlBind::Int(offset));
        let sql = format!(
            "SELECT u.id, u.login, u.admin, u.status, u.language, u.firstname, u.lastname, u.mail, u.identity_url, to_char(u.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(u.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM users u{joins} WHERE {where_sql} ORDER BY {order_sql} LIMIT {limit_ph} OFFSET {offset_ph}"
        );
        let rows = fetch_all_bound(&sql, &select_binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let mut profiles = Vec::with_capacity(rows.len());
        for row in &rows {
            profiles.push(user_profile_from_row(row)?);
        }
        Ok((total, profiles))
    }

    async fn list_possible_assignee_profiles(
        &self,
        work_package_id: i64,
        project_id: i64,
        filters: &PrincipalFilterSet,
        orders: &[ListOrder],
        user_format: &str,
        include_email: bool,
    ) -> Result<Vec<UserProfile>, RepoError> {
        let mut binds: Vec<SqlBind> = vec![SqlBind::Int(work_package_id), SqlBind::Int(project_id)];
        let mut conditions: Vec<String> = vec![
            "u.\"type\" = 'User'".to_string(),
            "u.status <> 3".to_string(),
            "(EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission = 'work_package_assigned' WHERE m.user_id = u.id AND m.project_id = $2 AND m.entity_type IS NULL AND m.entity_id IS NULL) OR EXISTS (SELECT 1 FROM members m2 JOIN member_roles mr2 ON mr2.member_id = m2.id JOIN role_permissions rp2 ON rp2.role_id = mr2.role_id AND rp2.permission = 'work_package_assigned' WHERE m2.user_id = u.id AND m2.entity_type = 'WorkPackage' AND m2.entity_id = $1))".to_string(),
        ];
        apply_principal_filters(
            filters,
            user_format,
            include_email,
            &mut conditions,
            &mut binds,
        );
        let where_sql = conditions.join(" AND ");
        let order_sql = principal_order_sql(orders, user_format);
        let sql = format!(
            "SELECT u.id, u.login, u.admin, u.status, u.language, u.firstname, u.lastname, u.mail, u.identity_url, to_char(u.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(u.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM users u WHERE {where_sql} ORDER BY {order_sql}"
        );
        let rows = fetch_all_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        rows.iter().map(user_profile_from_row).collect()
    }

    async fn list_possible_assignee_profiles_for_project(
        &self,
        project_id: i64,
        filters: &PrincipalFilterSet,
        orders: &[ListOrder],
        user_format: &str,
        include_email: bool,
    ) -> Result<Vec<UserProfile>, RepoError> {
        let mut binds: Vec<SqlBind> = vec![SqlBind::Int(project_id)];
        let mut conditions: Vec<String> = vec![
            "u.\"type\" = 'User'".to_string(),
            "u.status <> 3".to_string(),
            "EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission = 'work_package_assigned' WHERE m.user_id = u.id AND m.project_id = $1 AND m.entity_type IS NULL AND m.entity_id IS NULL)".to_string(),
        ];
        apply_principal_filters(
            filters,
            user_format,
            include_email,
            &mut conditions,
            &mut binds,
        );
        let where_sql = conditions.join(" AND ");
        let order_sql = principal_order_sql(orders, user_format);
        let sql = format!(
            "SELECT u.id, u.login, u.admin, u.status, u.language, u.firstname, u.lastname, u.mail, u.identity_url, to_char(u.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(u.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM users u WHERE {where_sql} ORDER BY {order_sql}"
        );
        let rows = fetch_all_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        rows.iter().map(user_profile_from_row).collect()
    }

    async fn list_visible_work_package_ids_subset(
        &self,
        viewer: &UserRecord,
        ids: &[i64],
    ) -> Result<Vec<i64>, RepoError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut binds: Vec<SqlBind> = Vec::new();
        let placeholders = int_in_clause_i64(ids, &mut binds);
        let visible = work_package_visible_exists(&mut binds, viewer, "wpo.id");
        let sql = format!(
            "SELECT wpo.id FROM work_packages wpo WHERE wpo.id IN ({placeholders}) AND {visible} ORDER BY wpo.id ASC"
        );
        let rows = fetch_all_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            out.push(row.try_get("id").map_err(repo_error)?);
        }
        Ok(out)
    }

    async fn list_visible_message_ids_subset(
        &self,
        viewer: &UserRecord,
        ids: &[i64],
    ) -> Result<Vec<i64>, RepoError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut binds: Vec<SqlBind> = Vec::new();
        let placeholders = int_in_clause_i64(ids, &mut binds);
        let admin_ph = next_ph(&mut binds, SqlBind::Bool(viewer.active_admin()));
        let uid_ph = next_ph(&mut binds, SqlBind::Int(viewer.id));
        let sql = format!(
            "SELECT DISTINCT m.id FROM messages m JOIN forums f ON f.id = m.forum_id JOIN projects p ON p.id = f.project_id WHERE m.id IN ({placeholders}) AND p.active = true AND ({admin_ph}::boolean OR p.public = true OR EXISTS (SELECT 1 FROM members mm WHERE mm.user_id = {uid_ph} AND mm.project_id = p.id)) ORDER BY m.id ASC"
        );
        let rows = fetch_all_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            out.push(row.try_get("id").map_err(repo_error)?);
        }
        Ok(out)
    }

    async fn user_has_any_visible_work_package(
        &self,
        viewer: &UserRecord,
    ) -> Result<bool, RepoError> {
        if !viewer.authorizable() {
            return Ok(false);
        }
        let mut binds: Vec<SqlBind> = Vec::new();
        let visible = work_package_visible_exists(&mut binds, viewer, "wp.id");
        let sql = format!("SELECT EXISTS (SELECT 1 FROM work_packages wp WHERE {visible})");
        let mut query = sqlx::query_scalar::<_, bool>(&sql);
        for bind in &binds {
            query = match bind {
                SqlBind::Int(value) => query.bind(*value),
                SqlBind::Bool(value) => query.bind(*value),
                SqlBind::Text(value) => query.bind(value.clone()),
            };
        }
        let exists = query.fetch_one(&self.pool).await.map_err(repo_error)?;
        Ok(exists)
    }

    async fn list_projects_with_visible_work_packages(
        &self,
        viewer: &UserRecord,
    ) -> Result<Vec<i64>, RepoError> {
        if viewer.active_admin() {
            let rows = sqlx::query(
                "SELECT projects.id FROM projects WHERE (projects.id IN (SELECT work_packages.project_id FROM work_packages WHERE work_packages.id IN (SELECT work_packages.id FROM work_packages INNER JOIN projects ON projects.id = work_packages.project_id INNER JOIN enabled_modules ON projects.id = enabled_modules.project_id AND enabled_modules.name IN ('work_package_tracking') AND projects.active = TRUE WHERE projects.active = TRUE)) OR projects.id IN (SELECT projects.id FROM projects INNER JOIN enabled_modules ON projects.id = enabled_modules.project_id AND enabled_modules.name IN ('work_package_tracking') AND projects.active = TRUE WHERE projects.active = TRUE))",
            )
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?;
            return rows
                .iter()
                .map(|row| row.try_get::<i64, _>("id").map_err(repo_error))
                .collect();
        }
        let mut binds: Vec<SqlBind> = Vec::new();
        let wp_visible = work_package_visible_exists(&mut binds, viewer, "wp.id");
        let project_visible =
            project_permission_visibility_clause(&mut binds, viewer, "view_work_packages");
        let sql = format!(
            "SELECT pr.id FROM projects pr WHERE (pr.id IN (SELECT wp.project_id FROM work_packages wp WHERE {wp_visible}) OR pr.id IN (SELECT p.id FROM projects p WHERE {project_visible}))"
        );
        let rows = fetch_all_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let mut ids = Vec::with_capacity(rows.len());
        for row in &rows {
            ids.push(row.try_get::<i64, _>("id").map_err(repo_error)?);
        }
        Ok(ids)
    }

    async fn find_shared_time_entry_activity(
        &self,
        id: i64,
    ) -> Result<Option<TimeEntryActivityRecord>, RepoError> {
        let row = sqlx::query(
            "SELECT id, name, position, is_default, active FROM enumerations WHERE type = 'TimeEntryActivity' AND project_id IS NULL AND id = $1 ORDER BY position ASC LIMIT 1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(repo_error)?;
        match row {
            None => Ok(None),
            Some(row) => Ok(Some(TimeEntryActivityRecord {
                id: row.try_get("id").map_err(repo_error)?,
                name: row.try_get("name").map_err(repo_error)?,
                position: row.try_get("position").map_err(repo_error)?,
                is_default: row.try_get("is_default").map_err(repo_error)?,
                active: row.try_get("active").map_err(repo_error)?,
            })),
        }
    }

    async fn user_can_access_time_entries_activity(
        &self,
        viewer: &UserRecord,
    ) -> Result<bool, RepoError> {
        if !viewer.authorizable() {
            return Ok(false);
        }
        if viewer.active_admin() {
            let exists = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'costs' WHERE p.active = true)",
            )
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
            return Ok(exists);
        }
        let perms = "('edit_own_time_entries', 'log_time', 'view_time_entries', 'edit_time_entries', 'manage_project_activities')";
        if viewer.is_anonymous() {
            let sql = format!(
                "SELECT EXISTS (SELECT 1 FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'costs' WHERE p.active = true AND p.public = true AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN {perms} WHERE r.builtin = 2))"
            );
            let exists = sqlx::query_scalar::<_, bool>(&sql)
                .fetch_one(&self.pool)
                .await
                .map_err(repo_error)?;
            return Ok(exists);
        }
        let sql = format!(
            "SELECT EXISTS (SELECT 1 FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'costs' WHERE p.active = true AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id WHERE m.user_id = $1 AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL AND rp.permission IN {perms}) OR EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id WHERE m.user_id = $1 AND m.project_id = p.id AND m.entity_type = 'WorkPackage' AND rp.permission = 'edit_own_time_entries') OR (p.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = $1 AND m2.project_id = p.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN {perms} WHERE r.builtin = 1))))"
        );
        let exists = sqlx::query_scalar::<_, bool>(&sql)
            .bind(viewer.id)
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
        Ok(exists)
    }

    async fn user_can_list_time_entry_available_projects(
        &self,
        viewer: &UserRecord,
    ) -> Result<bool, RepoError> {
        if !viewer.authorizable() {
            return Ok(false);
        }
        if viewer.active_admin() {
            let exists = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'costs' WHERE p.active = true)",
            )
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
            return Ok(exists);
        }
        let perms = "('edit_own_time_entries', 'log_time', 'edit_time_entries')";
        if viewer.is_anonymous() {
            let sql = format!(
                "SELECT EXISTS (SELECT 1 FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'costs' WHERE p.active = true AND p.public = true AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN {perms} WHERE r.builtin = 2))"
            );
            let exists = sqlx::query_scalar::<_, bool>(&sql)
                .fetch_one(&self.pool)
                .await
                .map_err(repo_error)?;
            return Ok(exists);
        }
        let sql = format!(
            "SELECT EXISTS (SELECT 1 FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'costs' WHERE p.active = true AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id WHERE m.user_id = $1 AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL AND rp.permission IN {perms}) OR (p.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = $1 AND m2.project_id = p.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN {perms} WHERE r.builtin = 1)) OR EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id WHERE m.user_id = $1 AND m.project_id = p.id AND m.entity_type = 'WorkPackage' AND rp.permission = 'edit_own_time_entries' AND EXISTS (SELECT 1 FROM work_packages wp WHERE wp.id = m.entity_id AND wp.project_id = p.id))))"
        );
        let exists = sqlx::query_scalar::<_, bool>(&sql)
            .bind(viewer.id)
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
        Ok(exists)
    }

    async fn user_has_project_permission_with_module_in_any_project(
        &self,
        user: &UserRecord,
        permissions: &[&str],
        module: &str,
    ) -> Result<bool, RepoError> {
        if !user.authorizable() || permissions.is_empty() {
            return Ok(false);
        }
        if user.active_admin() {
            let exists = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = $1 WHERE p.active = true)",
            )
            .bind(module)
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
            return Ok(exists);
        }
        let list = permissions
            .iter()
            .map(|permission| format!("'{}'", permission.replace('\'', "''")))
            .collect::<Vec<_>>()
            .join(", ");
        if user.is_anonymous() {
            let sql = format!(
                "SELECT EXISTS (SELECT 1 FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = $1 JOIN roles r ON r.builtin = 2 JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN ({list}) WHERE p.active = true AND p.public = true)"
            );
            let exists = sqlx::query_scalar::<_, bool>(&sql)
                .bind(module)
                .fetch_one(&self.pool)
                .await
                .map_err(repo_error)?;
            return Ok(exists);
        }
        let sql = format!(
            "SELECT EXISTS (SELECT 1 FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = $1 WHERE p.active = true AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id WHERE m.user_id = $2 AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL AND rp.permission IN ({list})) OR (p.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = $2 AND m2.project_id = p.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN ({list}) WHERE r.builtin = 1))))"
        );
        let exists = sqlx::query_scalar::<_, bool>(&sql)
            .bind(module)
            .bind(user.id)
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
        Ok(exists)
    }

    async fn user_has_global_permission(
        &self,
        viewer: &UserRecord,
        permission: &str,
    ) -> Result<bool, RepoError> {
        if !viewer.authorizable() {
            return Ok(false);
        }
        if viewer.active_admin() {
            return Ok(true);
        }
        if viewer.is_anonymous() {
            return Ok(false);
        }
        let exists = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id WHERE m.user_id = $1 AND m.project_id IS NULL AND m.entity_type IS NULL AND m.entity_id IS NULL AND rp.permission = $2) OR EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id WHERE r.builtin = 8 AND rp.permission = $2)",
        )
        .bind(viewer.id)
        .bind(permission)
        .fetch_one(&self.pool)
        .await
        .map_err(repo_error)?;
        Ok(exists)
    }

    async fn project_workspace_type(&self, id: i64) -> Result<Option<String>, RepoError> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT workspace_type FROM projects WHERE id = $1 LIMIT 1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(repo_error)?;
        Ok(value)
    }

    async fn project_enabled_internal_comments(&self, id: i64) -> Result<Option<bool>, RepoError> {
        let value = sqlx::query_scalar::<_, bool>(
            "SELECT COALESCE((settings ->> 'enabled_internal_comments')::boolean, false) FROM projects WHERE id = $1 LIMIT 1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(repo_error)?;
        Ok(value)
    }

    async fn list_enabled_types(&self, project_id: i64) -> Result<Vec<TypeView>, RepoError> {
        let rows = sqlx::query(
            "SELECT t.id, t.name, t.description, c.hexcode AS color_hexcode, t.position, t.is_milestone, EXISTS (SELECT 1 FROM type_variants v WHERE v.type_id = t.id AND v.enabled_in_new_projects) AS is_default, to_char(t.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(t.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM types t JOIN project_types pt ON pt.type_id = t.id LEFT JOIN colors c ON c.id = t.color_id WHERE pt.project_id = $1 ORDER BY t.position ASC",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        rows.iter().map(type_from_row).collect()
    }

    async fn list_categories_for_project(
        &self,
        project_id: i64,
    ) -> Result<Vec<CategoryRecord>, RepoError> {
        let rows = sqlx::query(
            "SELECT c.id, c.name, c.project_id, p.name AS project_name, c.assigned_to_id FROM categories c JOIN projects p ON p.id = c.project_id WHERE c.project_id = $1 ORDER BY c.name ASC, c.id ASC",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        let mut records = Vec::with_capacity(rows.len());
        for row in &rows {
            records.push(CategoryRecord {
                id: row.try_get("id").map_err(repo_error)?,
                name: row.try_get("name").map_err(repo_error)?,
                project_id: row.try_get("project_id").map_err(repo_error)?,
                project_name: row.try_get("project_name").map_err(repo_error)?,
                assigned_to_id: row.try_get("assigned_to_id").map_err(repo_error)?,
            });
        }
        Ok(records)
    }

    async fn list_project_shared_versions(
        &self,
        project_id: i64,
    ) -> Result<Vec<VersionRecord>, RepoError> {
        self.list_project_shared_versions_filtered(project_id, &VersionFilterSet::default(), &[])
            .await
    }

    async fn list_project_shared_versions_filtered(
        &self,
        project_id: i64,
        filters: &VersionFilterSet,
        orders: &[ListOrder],
    ) -> Result<Vec<VersionRecord>, RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let project_ph = next_ph(&mut binds, SqlBind::Int(project_id));
        let mut conditions: Vec<String> = vec![project_shared_versions_scope_sql(&project_ph)];
        apply_version_filters_sql("v", filters, &mut conditions, &mut binds);
        let where_sql = conditions.join(" AND ");
        let order_sql = order_by_sql(orders, "v");
        let sql = format!(
            "SELECT v.id, v.project_id, p.name AS project_name, v.name, COALESCE(v.description, '') AS description, to_char(v.start_date, 'YYYY-MM-DD') AS start_date, to_char(v.effective_date, 'YYYY-MM-DD') AS end_date, v.status, v.sharing, to_char(v.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(v.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM versions v JOIN projects p ON p.id = v.project_id WHERE {where_sql} ORDER BY {order_sql}"
        );
        let rows = fetch_all_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        rows.iter().map(version_record_from_row).collect()
    }

    async fn find_day(&self, date: String) -> Result<Option<DayRecord>, RepoError> {
        let sql = "WITH bounds AS (SELECT date_trunc('month', CURRENT_DATE)::date AS from_date, (date_trunc('month', CURRENT_DATE) + interval '2 months' - interval '1 day')::date AS to_date), target AS (SELECT $1::date AS date) SELECT to_char(gs::date, 'YYYY-MM-DD') AS date, EXTRACT(ISODOW FROM gs)::integer AS day_of_week, COALESCE(POSITION(EXTRACT(ISODOW FROM gs)::text IN sv.value) > 0, TRUE) AS weekday_working, (COALESCE(POSITION(EXTRACT(ISODOW FROM gs)::text IN sv.value) > 0, TRUE) AND nwd.id IS NULL) AS working, nwd.name AS non_working_name FROM bounds b CROSS JOIN target t CROSS JOIN LATERAL generate_series(t.date::timestamp, t.date::timestamp, interval '1 day') gs LEFT JOIN LATERAL (SELECT value FROM settings WHERE name = 'working_days' LIMIT 1) sv ON TRUE LEFT JOIN non_working_days nwd ON nwd.date = gs::date WHERE t.date BETWEEN b.from_date AND b.to_date LIMIT 1";
        let row = sqlx::query(sql)
            .bind(date)
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        match row {
            None => Ok(None),
            Some(row) => Ok(Some(DayRecord {
                date: row.try_get("date").map_err(repo_error)?,
                day_of_week: row.try_get("day_of_week").map_err(repo_error)?,
                weekday_working: row.try_get("weekday_working").map_err(repo_error)?,
                working: row.try_get("working").map_err(repo_error)?,
                non_working_name: row.try_get("non_working_name").map_err(repo_error)?,
            })),
        }
    }

    async fn find_user_working_hours(
        &self,
        user_id: i64,
        id: i64,
    ) -> Result<Option<UserWorkingHoursRecord>, RepoError> {
        let row = sqlx::query(
            "SELECT id, user_id, to_char(valid_from, 'YYYY-MM-DD') AS valid_from, monday, tuesday, wednesday, thursday, friday, saturday, sunday, availability_factor FROM user_working_hours WHERE user_id = $1 AND id = $2 LIMIT 1",
        )
        .bind(user_id)
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(repo_error)?;
        match row {
            None => Ok(None),
            Some(row) => Ok(Some(UserWorkingHoursRecord {
                id: row.try_get("id").map_err(repo_error)?,
                user_id: row.try_get("user_id").map_err(repo_error)?,
                valid_from: row.try_get("valid_from").map_err(repo_error)?,
                monday: row.try_get("monday").map_err(repo_error)?,
                tuesday: row.try_get("tuesday").map_err(repo_error)?,
                wednesday: row.try_get("wednesday").map_err(repo_error)?,
                thursday: row.try_get("thursday").map_err(repo_error)?,
                friday: row.try_get("friday").map_err(repo_error)?,
                saturday: row.try_get("saturday").map_err(repo_error)?,
                sunday: row.try_get("sunday").map_err(repo_error)?,
                availability_factor: row.try_get("availability_factor").map_err(repo_error)?,
            })),
        }
    }

    async fn find_user_non_working_time(
        &self,
        user_id: i64,
        id: i64,
    ) -> Result<Option<UserNonWorkingTimeRecord>, RepoError> {
        let row = sqlx::query(
            "SELECT id, user_id, to_char(start_date, 'YYYY-MM-DD') AS start_date, to_char(end_date, 'YYYY-MM-DD') AS end_date FROM user_non_working_times WHERE user_id = $1 AND id = $2 LIMIT 1",
        )
        .bind(user_id)
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(repo_error)?;
        match row {
            None => Ok(None),
            Some(row) => Ok(Some(UserNonWorkingTimeRecord {
                id: row.try_get("id").map_err(repo_error)?,
                user_id: row.try_get("user_id").map_err(repo_error)?,
                start_date: row.try_get("start_date").map_err(repo_error)?,
                end_date: row.try_get("end_date").map_err(repo_error)?,
            })),
        }
    }

    async fn list_days(
        &self,
        from: Option<String>,
        to: Option<String>,
    ) -> Result<Vec<DayRecord>, RepoError> {
        let sql = "WITH bounds AS (SELECT CASE WHEN $1::date IS NOT NULL THEN $1::date WHEN $2::date IS NOT NULL THEN date_trunc('month', $2::date)::date ELSE date_trunc('month', CURRENT_DATE)::date END AS from_date, CASE WHEN $2::date IS NOT NULL THEN $2::date WHEN $1::date IS NOT NULL THEN (date_trunc('month', $1::date) + interval '2 months' - interval '1 day')::date ELSE (date_trunc('month', CURRENT_DATE) + interval '2 months' - interval '1 day')::date END AS to_date) SELECT to_char(gs::date, 'YYYY-MM-DD') AS date, EXTRACT(ISODOW FROM gs)::integer AS day_of_week, COALESCE(POSITION(EXTRACT(ISODOW FROM gs)::text IN sv.value) > 0, TRUE) AS weekday_working, (COALESCE(POSITION(EXTRACT(ISODOW FROM gs)::text IN sv.value) > 0, TRUE) AND nwd.id IS NULL) AS working, nwd.name AS non_working_name FROM bounds b CROSS JOIN LATERAL generate_series(b.from_date::timestamp, b.to_date::timestamp, interval '1 day') gs LEFT JOIN LATERAL (SELECT value FROM settings WHERE name = 'working_days' LIMIT 1) sv ON TRUE LEFT JOIN non_working_days nwd ON nwd.date = gs::date ORDER BY gs::date ASC";
        let rows = sqlx::query(sql)
            .bind(from)
            .bind(to)
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?;
        let mut records = Vec::with_capacity(rows.len());
        for row in &rows {
            records.push(DayRecord {
                date: row.try_get("date").map_err(repo_error)?,
                day_of_week: row.try_get("day_of_week").map_err(repo_error)?,
                weekday_working: row.try_get("weekday_working").map_err(repo_error)?,
                working: row.try_get("working").map_err(repo_error)?,
                non_working_name: row.try_get("non_working_name").map_err(repo_error)?,
            });
        }
        Ok(records)
    }

    async fn working_days(&self) -> Result<Vec<i64>, RepoError> {
        let row = sqlx::query("SELECT value FROM settings WHERE name = 'working_days' LIMIT 1")
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        let Some(row) = row else {
            return Ok(Vec::new());
        };
        let raw: Option<String> = row.try_get("value").map_err(repo_error)?;
        let Some(raw) = raw else {
            return Ok(Vec::new());
        };
        Ok(raw
            .lines()
            .filter_map(|line| {
                line.trim()
                    .strip_prefix("- ")
                    .and_then(|value| value.trim().parse::<i64>().ok())
            })
            .collect())
    }

    async fn list_non_working_days(&self) -> Result<Vec<NonWorkingDayRecord>, RepoError> {
        let rows = sqlx::query(
            "SELECT id, name, to_char(date, 'YYYY-MM-DD') AS date FROM non_working_days ORDER BY date ASC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        let mut records = Vec::with_capacity(rows.len());
        for row in &rows {
            records.push(NonWorkingDayRecord {
                id: row.try_get("id").map_err(repo_error)?,
                name: row.try_get("name").map_err(repo_error)?,
                date: row.try_get("date").map_err(repo_error)?,
            });
        }
        Ok(records)
    }

    async fn find_non_working_day(
        &self,
        date: &str,
    ) -> Result<Option<NonWorkingDayRecord>, RepoError> {
        let row = sqlx::query(
            "SELECT id, name, to_char(date, 'YYYY-MM-DD') AS date FROM non_working_days WHERE date = $1::date LIMIT 1",
        )
        .bind(date)
        .fetch_optional(&self.pool)
        .await
        .map_err(repo_error)?;
        match row {
            None => Ok(None),
            Some(row) => Ok(Some(NonWorkingDayRecord {
                id: row.try_get("id").map_err(repo_error)?,
                name: row.try_get("name").map_err(repo_error)?,
                date: row.try_get("date").map_err(repo_error)?,
            })),
        }
    }

    async fn list_visible_views_page(
        &self,
        viewer: &UserRecord,
        filters: &ViewFilterSet,
        orders: &[ListOrder],
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<ViewListRecord>), RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let uid_ph = next_ph(&mut binds, SqlBind::Int(viewer.id));
        let admin_ph = next_ph(&mut binds, SqlBind::Bool(viewer.active_admin()));
        let anon_ph = next_ph(&mut binds, SqlBind::Bool(viewer.is_anonymous()));
        let project_allowed = format!(
            "(p2.active = true AND EXISTS (SELECT 1 FROM enabled_modules em WHERE em.project_id = p2.id AND em.name = 'work_package_tracking') AND ({admin_ph}::boolean OR ({anon_ph}::boolean AND p2.public = true AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_work_packages' WHERE r.builtin = 2)) OR (NOT {admin_ph}::boolean AND NOT {anon_ph}::boolean AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id WHERE m.user_id = {uid_ph} AND m.project_id = p2.id AND m.entity_type IS NULL AND m.entity_id IS NULL AND rp.permission = 'view_work_packages') OR (p2.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = {uid_ph} AND m2.project_id = p2.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_work_packages' WHERE r.builtin = 1))))))"
        );
        let any_allowed = self
            .user_has_project_permission_with_module_in_any_project(
                viewer,
                &["view_work_packages"],
                "work_package_tracking",
            )
            .await?;
        let any_ph = next_ph(&mut binds, SqlBind::Bool(any_allowed));
        let visibility = format!(
            "(((q.user_id = {uid_ph} OR q.public = true) AND q.project_id IN (SELECT p2.id FROM projects p2 WHERE {project_allowed})) OR ({any_ph}::boolean AND q.project_id IS NULL AND (q.public = true OR q.user_id = {uid_ph})))"
        );
        let mut conditions: Vec<String> = vec![visibility];
        if let Some(filter) = &filters.project {
            apply_member_list_filter("q.project_id", filter, &mut conditions, &mut binds);
        }
        if let Some(filter) = &filters.type_filter {
            match &filter.op {
                MemberListOp::In => {
                    if filter.types.is_empty() {
                        conditions.push("1 = 0".to_string());
                    } else {
                        let placeholders = text_in_clause(&filter.types, &mut binds);
                        conditions.push(format!("v.type IN ({placeholders})"));
                    }
                }
                MemberListOp::NotIn => {
                    if !filter.types.is_empty() {
                        let placeholders = text_in_clause(&filter.types, &mut binds);
                        conditions.push(format!("v.type NOT IN ({placeholders})"));
                    }
                }
                MemberListOp::Any => conditions.push("v.type IS NOT NULL".to_string()),
                MemberListOp::None => conditions.push("v.type IS NULL".to_string()),
            }
        }
        let where_sql = conditions.join(" AND ");
        let count_sql = format!(
            "SELECT COUNT(*) FROM views v JOIN queries q ON q.id = v.query_id WHERE {where_sql}"
        );
        let total = fetch_scalar_i64_bound(&count_sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        if limit <= 0 {
            return Ok((total, Vec::new()));
        }
        let order_sql = order_by_sql(orders, "v");
        let mut select_binds = binds.clone();
        let limit_ph = next_ph(&mut select_binds, SqlBind::Int(limit));
        let offset_ph = next_ph(&mut select_binds, SqlBind::Int(offset));
        let sql = format!(
            "SELECT v.id, v.type AS view_type, v.query_id, q.name AS query_name, q.public, q.starred, q.project_id, p.name AS project_name, to_char(v.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(v.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM views v JOIN queries q ON q.id = v.query_id LEFT JOIN projects p ON p.id = q.project_id WHERE {where_sql} ORDER BY {order_sql} LIMIT {limit_ph} OFFSET {offset_ph}"
        );
        let rows = fetch_all_bound(&sql, &select_binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let mut records = Vec::with_capacity(rows.len());
        for row in &rows {
            records.push(ViewListRecord {
                id: row.try_get("id").map_err(repo_error)?,
                view_type: row.try_get("view_type").map_err(repo_error)?,
                query_id: row.try_get("query_id").map_err(repo_error)?,
                name: row.try_get("query_name").map_err(repo_error)?,
                public: row.try_get("public").map_err(repo_error)?,
                starred: row.try_get("starred").map_err(repo_error)?,
                project_id: row.try_get("project_id").map_err(repo_error)?,
                project_name: row.try_get("project_name").map_err(repo_error)?,
                created_at: row.try_get("created_at_iso").map_err(repo_error)?,
                updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
            });
        }
        Ok((total, records))
    }

    async fn find_visible_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<ViewListRecord>, RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let uid_ph = next_ph(&mut binds, SqlBind::Int(viewer.id));
        let admin_ph = next_ph(&mut binds, SqlBind::Bool(viewer.active_admin()));
        let anon_ph = next_ph(&mut binds, SqlBind::Bool(viewer.is_anonymous()));
        let project_allowed = format!(
            "(p2.active = true AND EXISTS (SELECT 1 FROM enabled_modules em WHERE em.project_id = p2.id AND em.name = 'work_package_tracking') AND ({admin_ph}::boolean OR ({anon_ph}::boolean AND p2.public = true AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_work_packages' WHERE r.builtin = 2)) OR (NOT {admin_ph}::boolean AND NOT {anon_ph}::boolean AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id WHERE m.user_id = {uid_ph} AND m.project_id = p2.id AND m.entity_type IS NULL AND m.entity_id IS NULL AND rp.permission = 'view_work_packages') OR (p2.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = {uid_ph} AND m2.project_id = p2.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_work_packages' WHERE r.builtin = 1))))))"
        );
        let any_allowed = self
            .user_has_project_permission_with_module_in_any_project(
                viewer,
                &["view_work_packages"],
                "work_package_tracking",
            )
            .await?;
        let any_ph = next_ph(&mut binds, SqlBind::Bool(any_allowed));
        let visibility = format!(
            "(((q.user_id = {uid_ph} OR q.public = true) AND q.project_id IN (SELECT p2.id FROM projects p2 WHERE {project_allowed})) OR ({any_ph}::boolean AND q.project_id IS NULL AND (q.public = true OR q.user_id = {uid_ph})))"
        );
        let id_ph = next_ph(&mut binds, SqlBind::Int(id));
        let sql = format!(
            "SELECT v.id, v.type AS view_type, v.query_id, q.name AS query_name, q.public, q.starred, q.project_id, p.name AS project_name, to_char(v.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(v.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM views v JOIN queries q ON q.id = v.query_id LEFT JOIN projects p ON p.id = q.project_id WHERE {visibility} AND v.id = {id_ph} LIMIT 1"
        );
        let rows = fetch_all_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        Ok(Some(ViewListRecord {
            id: row.try_get("id").map_err(repo_error)?,
            view_type: row.try_get("view_type").map_err(repo_error)?,
            query_id: row.try_get("query_id").map_err(repo_error)?,
            name: row.try_get("query_name").map_err(repo_error)?,
            public: row.try_get("public").map_err(repo_error)?,
            starred: row.try_get("starred").map_err(repo_error)?,
            project_id: row.try_get("project_id").map_err(repo_error)?,
            project_name: row.try_get("project_name").map_err(repo_error)?,
            created_at: row.try_get("created_at_iso").map_err(repo_error)?,
            updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
        }))
    }

    async fn list_visible_meetings_page(
        &self,
        viewer: &UserRecord,
        filters: &MeetingListFilterSet,
        orders: &[ListOrder],
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<MeetingRecord>), RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let visibility = meeting_visibility_clause(viewer, &mut binds);
        let mut conditions: Vec<String> = vec![format!(
            "{visibility} AND m.template = false AND m.state <> 4"
        )];
        if let Some(filter) = &filters.project {
            apply_member_list_filter("m.project_id", filter, &mut conditions, &mut binds);
        }
        if let Some(title) = &filters.title {
            if title.tokens.is_empty() {
                conditions.push(if title.negated {
                    "1 = 1".to_string()
                } else {
                    "1 = 0".to_string()
                });
            } else {
                let mut meeting_tokens = Vec::with_capacity(title.tokens.len());
                let mut recurring_tokens = Vec::with_capacity(title.tokens.len());
                for token in &title.tokens {
                    let pattern = format!("%{}%", escape_like(token));
                    let meeting_ph = next_ph(&mut binds, SqlBind::Text(pattern.clone()));
                    meeting_tokens.push(format!("m.title ILIKE {meeting_ph}"));
                    let recurring_ph = next_ph(&mut binds, SqlBind::Text(pattern));
                    recurring_tokens.push(format!("rm.title ILIKE {recurring_ph}"));
                }
                let matches = format!(
                    "(({}) OR ({}))",
                    meeting_tokens.join(" AND "),
                    recurring_tokens.join(" AND ")
                );
                if title.negated {
                    conditions.push(format!("(NOT COALESCE({matches}, FALSE))"));
                } else {
                    conditions.push(matches);
                }
            }
        }
        if let Some(ids) = &filters.state_ids {
            if ids.is_empty() {
                conditions.push(if filters.state_negated {
                    "1 = 1".to_string()
                } else {
                    "1 = 0".to_string()
                });
            } else {
                let placeholders = int_in_clause_i64(ids, &mut binds);
                if filters.state_negated {
                    conditions.push(format!(
                        "(m.state IS NULL OR m.state NOT IN ({placeholders}))"
                    ));
                } else if ids.contains(&-1) {
                    conditions.push(format!("(m.state IS NULL OR m.state IN ({placeholders}))"));
                } else {
                    conditions.push(format!("m.state IN ({placeholders})"));
                }
            }
        }
        if let Some(recurring) = filters.recurring {
            conditions.push(
                if recurring {
                    "m.recurring_meeting_id IS NOT NULL"
                } else {
                    "m.recurring_meeting_id IS NULL"
                }
                .to_string(),
            );
        }
        if let Some(ids) = &filters.author_ids {
            if ids.is_empty() {
                conditions.push("1 = 0".to_string());
            } else {
                let placeholders = int_in_clause_i64(ids, &mut binds);
                conditions.push(format!("m.author_id IN ({placeholders})"));
            }
        }
        if let Some(filter) = &filters.attended {
            apply_meeting_participant_filter("attended", filter, &mut conditions, &mut binds);
        }
        if let Some(filter) = &filters.invited {
            apply_meeting_participant_filter("invited", filter, &mut conditions, &mut binds);
        }
        if let Some((from, to)) = &filters.dates_interval {
            let from_ph = next_ph(
                &mut binds,
                SqlBind::Text(format!("{from} 23:59:59.999999+00")),
            );
            let to_ph = next_ph(
                &mut binds,
                SqlBind::Text(format!("{to} 23:59:59.999999+00")),
            );
            conditions.push(format!(
                "(m.start_time >= {from_ph}::timestamptz AND m.start_time <= {to_ph}::timestamptz)"
            ));
        }
        if let Some(time) = &filters.time {
            match time {
                MeetingTimeFilter::Upcoming => conditions
                    .push("m.start_time + (m.duration * interval '1 hour') >= NOW()".to_string()),
                MeetingTimeFilter::Past => conditions.push("m.start_time < NOW()".to_string()),
            }
        }
        let where_clause = conditions.join(" AND ");
        let title_join = if filters.title.is_some() {
            " LEFT JOIN recurring_meetings rm ON rm.id = m.recurring_meeting_id"
        } else {
            ""
        };
        let count_sql = format!(
            "SELECT COUNT(*) FROM meetings m JOIN projects p ON p.id = m.project_id{title_join} WHERE {where_clause}"
        );
        let total = fetch_scalar_i64_bound(&count_sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        if limit <= 0 {
            return Ok((total, Vec::new()));
        }
        let order_sql = order_by_sql(orders, "m");
        let mut select_binds = binds.clone();
        let limit_ph = next_ph(&mut select_binds, SqlBind::Int(limit));
        let offset_ph = next_ph(&mut select_binds, SqlBind::Int(offset));
        let sql = format!(
            "{MEETING_SELECT_COLUMNS}{title_join} WHERE {where_clause} ORDER BY {order_sql} LIMIT {limit_ph} OFFSET {offset_ph}"
        );
        let rows = fetch_all_bound(&sql, &select_binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let mut records = Vec::with_capacity(rows.len());
        for row in &rows {
            records.push(meeting_record_from_row(row)?);
        }
        Ok((total, records))
    }

    async fn find_visible_meeting(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<MeetingRecord>, RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let visibility = meeting_visibility_clause(viewer, &mut binds);
        let id_ph = next_ph(&mut binds, SqlBind::Int(id));
        let sql = format!(
            "{MEETING_SELECT_COLUMNS} WHERE {visibility} AND m.state <> 4 AND m.id = {id_ph} LIMIT 1"
        );
        let rows = fetch_all_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        match rows.first() {
            None => Ok(None),
            Some(row) => Ok(Some(meeting_record_from_row(row)?)),
        }
    }

    async fn list_meeting_participant_ids(&self, meeting_id: i64) -> Result<Vec<i64>, RepoError> {
        let rows = sqlx::query_scalar::<_, i64>(
            "SELECT user_id FROM meeting_participants WHERE meeting_id = $1 ORDER BY user_id ASC",
        )
        .bind(meeting_id)
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        Ok(rows)
    }

    async fn list_visible_recurring_meetings_page(
        &self,
        viewer: &UserRecord,
        filters: &RecurringMeetingFilterSet,
        orders: &[ListOrder],
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<RecurringMeetingRecord>), RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let visibility = meeting_visibility_clause(viewer, &mut binds);
        let mut conditions: Vec<String> = vec![visibility];
        if let Some(filter) = &filters.project {
            apply_member_list_filter("rm.project_id", filter, &mut conditions, &mut binds);
        }
        if let Some(ids) = &filters.author_ids {
            if ids.is_empty() {
                conditions.push("1 = 0".to_string());
            } else {
                let placeholders = int_in_clause_i64(ids, &mut binds);
                conditions.push(format!("rm.author_id IN ({placeholders})"));
            }
        }
        let where_sql = conditions.join(" AND ");
        let count_sql = format!(
            "SELECT COUNT(*) FROM recurring_meetings rm JOIN projects p ON p.id = rm.project_id WHERE {where_sql}"
        );
        let total = fetch_scalar_i64_bound(&count_sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        if limit <= 0 {
            return Ok((total, Vec::new()));
        }
        let order_sql = order_by_sql(orders, "rm");
        let mut select_binds = binds.clone();
        let limit_ph = next_ph(&mut select_binds, SqlBind::Int(limit));
        let offset_ph = next_ph(&mut select_binds, SqlBind::Int(offset));
        let sql = format!(
            "{RECURRING_MEETING_SELECT} WHERE {where_sql} ORDER BY {order_sql} LIMIT {limit_ph} OFFSET {offset_ph}"
        );
        let rows = fetch_all_bound(&sql, &select_binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let mut records = Vec::with_capacity(rows.len());
        for row in &rows {
            records.push(recurring_meeting_record_from_row(row)?);
        }
        Ok((total, records))
    }

    async fn find_visible_recurring_meeting(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<RecurringMeetingRecord>, RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let visibility = meeting_visibility_clause(viewer, &mut binds);
        let id_ph = next_ph(&mut binds, SqlBind::Int(id));
        let sql =
            format!("{RECURRING_MEETING_SELECT} WHERE {visibility} AND rm.id = {id_ph} LIMIT 1");
        let rows = fetch_all_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        match rows.first() {
            Some(row) => Ok(Some(recurring_meeting_record_from_row(row)?)),
            None => Ok(None),
        }
    }

    async fn list_recurring_meeting_occurrences(
        &self,
        recurring_meeting_id: i64,
        cancelled: bool,
    ) -> Result<Vec<MeetingOccurrenceRecord>, RepoError> {
        let binds = vec![SqlBind::Int(recurring_meeting_id)];
        let state_clause = if cancelled {
            "m.state = 4"
        } else {
            "m.state <> 4"
        };
        let sql = format!(
            r#"SELECT m.id, m.recurring_meeting_id, m.state, to_char(date_trunc('second', m.recurrence_start_time AT TIME ZONE 'UTC'), 'YYYY-MM-DD"T"HH24:MI:SS"Z"') AS start_time_iso FROM meetings m WHERE m.recurring_meeting_id = $1 AND m.template = false AND m.recurrence_start_time IS NOT NULL AND {state_clause} ORDER BY m.recurrence_start_time ASC, m.id ASC"#
        );
        let rows = fetch_all_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let mut records = Vec::with_capacity(rows.len());
        for row in &rows {
            records.push(MeetingOccurrenceRecord {
                start_time: row.try_get("start_time_iso").map_err(repo_error)?,
                state: Some(row.try_get("state").map_err(repo_error)?),
                meeting_id: Some(row.try_get("id").map_err(repo_error)?),
                recurring_meeting_id: row.try_get("recurring_meeting_id").map_err(repo_error)?,
            });
        }
        Ok(records)
    }

    async fn list_recurring_meeting_past_occurrences(
        &self,
        recurring_meeting_id: i64,
    ) -> Result<Vec<MeetingOccurrenceRecord>, RepoError> {
        let binds = vec![SqlBind::Int(recurring_meeting_id)];
        let sql = r#"SELECT m.id, m.recurring_meeting_id, m.state, to_char(date_trunc('second', m.recurrence_start_time AT TIME ZONE 'UTC'), 'YYYY-MM-DD"T"HH24:MI:SS"Z"') AS start_time_iso FROM meetings m WHERE m.recurring_meeting_id = $1 AND m.template = false AND m.recurrence_start_time IS NOT NULL AND m.state <> 4 AND m.recurrence_start_time < NOW() ORDER BY m.recurrence_start_time DESC, m.id DESC"#;
        let rows = fetch_all_bound(sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let mut records = Vec::with_capacity(rows.len());
        for row in &rows {
            records.push(MeetingOccurrenceRecord {
                start_time: row.try_get("start_time_iso").map_err(repo_error)?,
                state: Some(row.try_get("state").map_err(repo_error)?),
                meeting_id: Some(row.try_get("id").map_err(repo_error)?),
                recurring_meeting_id: row.try_get("recurring_meeting_id").map_err(repo_error)?,
            });
        }
        Ok(records)
    }

    async fn list_recurring_meeting_upcoming_occurrences(
        &self,
        recurring_meeting_id: i64,
        limit: i64,
    ) -> Result<Vec<MeetingOccurrenceRecord>, RepoError> {
        let persisted_binds = vec![SqlBind::Int(recurring_meeting_id)];
        let persisted_sql = r#"SELECT m.id, m.recurring_meeting_id, m.state, to_char(m.recurrence_start_time AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"') AS start_us, to_char(date_trunc('second', m.recurrence_start_time AT TIME ZONE 'UTC'), 'YYYY-MM-DD"T"HH24:MI:SS"Z"') AS start_time_iso FROM meetings m WHERE m.recurring_meeting_id = $1 AND m.template = false AND m.recurrence_start_time IS NOT NULL AND m.start_time + (m.duration * interval '1 hour') >= NOW() ORDER BY m.recurrence_start_time ASC, m.id ASC"#;
        let persisted_rows = fetch_all_bound(persisted_sql, &persisted_binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let mut persisted: HashMap<String, MeetingOccurrenceRecord> = HashMap::new();
        for row in &persisted_rows {
            let start_us: String = row.try_get("start_us").map_err(repo_error)?;
            let record = MeetingOccurrenceRecord {
                start_time: row.try_get("start_time_iso").map_err(repo_error)?,
                state: Some(row.try_get("state").map_err(repo_error)?),
                meeting_id: Some(row.try_get("id").map_err(repo_error)?),
                recurring_meeting_id: row.try_get("recurring_meeting_id").map_err(repo_error)?,
            };
            persisted.insert(start_us, record);
        }
        let opened_keys: BTreeSet<String> = persisted
            .iter()
            .filter(|(_, record)| record.state != Some(4))
            .map(|(key, _)| key.clone())
            .collect();
        let requested = limit.saturating_add(opened_keys.len() as i64);
        let mut computed_iso: HashMap<String, String> = HashMap::new();
        if requested > 0 && limit >= 0 {
            let schedule_binds = vec![SqlBind::Int(recurring_meeting_id), SqlBind::Int(requested)];
            let schedule_sql = r#"WITH rm_base AS (
  SELECT rm.id, rm.time_zone, rm.frequency, rm.interval, rm.end_after, rm.end_date,
         rm.iterations, rm.monthly_day, rm.monthly_ordinal, rm.monthly_weekday,
         rm.start_time,
         (rm.start_time AT TIME ZONE rm.time_zone) AS start_local,
         COALESCE((SELECT m.duration FROM meetings m
                   WHERE m.recurring_meeting_id = rm.id AND m.template = true
                   ORDER BY m.id ASC LIMIT 1), 1) AS duration_hours
  FROM recurring_meetings rm
  WHERE rm.id = $1
),
calc AS (
  SELECT b.*,
         (NOW() - (b.duration_hours * interval '1 hour')) AS from_time
  FROM rm_base b
),
prep AS (
  SELECT c.*,
    CASE
      WHEN c.frequency IN (0,1,2) THEN
        GREATEST(0, FLOOR(EXTRACT(EPOCH FROM (((c.from_time AT TIME ZONE c.time_zone) - c.start_local))) / (GREATEST(c.interval,1) * CASE WHEN c.frequency = 2 THEN 7 ELSE 1 END * 86400.0))::bigint - 3)
      WHEN c.frequency IN (3,4) THEN
        GREATEST(0, FLOOR((((EXTRACT(YEAR FROM (c.from_time AT TIME ZONE c.time_zone)) - EXTRACT(YEAR FROM c.start_local)) * 12 + (EXTRACT(MONTH FROM (c.from_time AT TIME ZONE c.time_zone)) - EXTRACT(MONTH FROM c.start_local))) / GREATEST(c.interval,1))::numeric)::bigint - 2)
      ELSE 0
    END AS k_min
  FROM calc c
),
bounds AS (
  SELECT p.*,
    CASE
      WHEN p.end_after = 1 THEN GREATEST(COALESCE(p.iterations,0) * 2 + 20, 0)::bigint
      WHEN p.frequency = 1 THEN p.k_min + $2::bigint * 2 + 20
      WHEN p.frequency IN (3,4) THEN p.k_min + $2::bigint + 14
      ELSE p.k_min + $2::bigint + 10
    END AS k_max
  FROM prep p
),
series AS (
  SELECT b.*, gs.k
  FROM bounds b
  CROSS JOIN LATERAL generate_series(
    CASE WHEN b.end_after = 1 THEN 0::bigint ELSE b.k_min END,
    b.k_max
  ) AS gs(k)
),
base AS (
  SELECT s.*,
    CASE WHEN s.frequency = 4
      THEN date_trunc('month', s.start_local) + make_interval(months => (s.k * GREATEST(s.interval,1))::int)
      ELSE NULL
    END AS month_base,
    CASE lower(COALESCE(s.monthly_weekday,''))
      WHEN 'sunday' THEN 0 WHEN 'monday' THEN 1 WHEN 'tuesday' THEN 2
      WHEN 'wednesday' THEN 3 WHEN 'thursday' THEN 4 WHEN 'friday' THEN 5
      WHEN 'saturday' THEN 6 ELSE EXTRACT(DOW FROM s.start_local)::int
    END AS target_dow
  FROM series s
),
prepared AS (
  SELECT b.*,
    CASE WHEN b.month_base IS NOT NULL
      THEN (b.month_base + interval '1 month - 1 day')::date
      ELSE NULL
    END AS month_last
  FROM base b
),
local_occ AS (
  SELECT p.*,
    CASE p.frequency
      WHEN 0 THEN p.start_local + ((p.k * GREATEST(p.interval,1)) * interval '1 day')
      WHEN 2 THEN p.start_local + ((p.k * GREATEST(p.interval,1) * 7) * interval '1 day')
      WHEN 1 THEN p.start_local + (p.k * interval '1 day')
      WHEN 3 THEN
        date_trunc('month', p.start_local)
        + make_interval(months => (p.k * GREATEST(p.interval,1))::int)
        + ((COALESCE(p.monthly_day, EXTRACT(DAY FROM p.start_local)::int) - 1) * interval '1 day')
        + (p.start_local - date_trunc('day', p.start_local))
      WHEN 4 THEN (
        CASE WHEN COALESCE(p.monthly_ordinal,1) = -1 THEN
          (p.month_last - ((EXTRACT(DOW FROM p.month_last)::int - p.target_dow + 7) % 7))::timestamp
        ELSE
          (p.month_base::date + ((p.target_dow - EXTRACT(DOW FROM p.month_base::date)::int + 7) % 7) + (COALESCE(p.monthly_ordinal,1) - 1) * 7)::timestamp
        END
        + (p.start_local - date_trunc('day', p.start_local))
      )
      ELSE p.start_local
    END AS occ_local
  FROM prepared p
),
valid AS (
  SELECT o.*,
         (o.occ_local AT TIME ZONE o.time_zone) AS occ_utc
  FROM local_occ o
  WHERE
    CASE o.frequency
      WHEN 3 THEN EXTRACT(DAY FROM o.occ_local)::int = COALESCE(o.monthly_day, EXTRACT(DAY FROM o.start_local)::int)
      WHEN 4 THEN date_trunc('month', o.occ_local) = o.month_base
      WHEN 1 THEN EXTRACT(ISODOW FROM o.occ_local) BETWEEN 1 AND 5
      ELSE TRUE
    END
),
ranked AS (
  SELECT v.*, ROW_NUMBER() OVER (ORDER BY v.occ_utc, v.k) AS ord
  FROM valid v
),
filtered AS (
  SELECT r.*
  FROM ranked r
  WHERE r.occ_utc >= r.from_time
    AND (r.end_after <> 0 OR r.end_date IS NULL OR r.occ_utc <= (((r.end_date + 1)::timestamp) AT TIME ZONE 'UTC'))
    AND (r.end_after <> 1 OR r.ord <= COALESCE(r.iterations,0))
)
SELECT to_char(f.occ_utc AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"') AS start_us,
       to_char(date_trunc('second', f.occ_utc AT TIME ZONE 'UTC'), 'YYYY-MM-DD"T"HH24:MI:SS"Z"') AS start_iso
FROM filtered f
ORDER BY f.occ_utc ASC
LIMIT $2"#;
            let schedule_rows = fetch_all_bound(schedule_sql, &schedule_binds, &self.pool)
                .await
                .map_err(repo_error)?;
            let mut computed: Vec<(String, String)> = Vec::new();
            for row in &schedule_rows {
                let start_us: String = row.try_get("start_us").map_err(repo_error)?;
                if opened_keys.contains(&start_us) {
                    continue;
                }
                let iso: String = row.try_get("start_iso").map_err(repo_error)?;
                computed.push((start_us, iso));
                if computed.len() as i64 >= limit {
                    break;
                }
            }
            if limit > 0 {
                for (key, iso) in computed {
                    computed_iso.insert(key, iso);
                }
            }
        }
        let mut all_keys: BTreeSet<String> = opened_keys;
        for key in computed_iso.keys() {
            all_keys.insert(key.clone());
        }
        let mut records = Vec::with_capacity(all_keys.len());
        for key in all_keys {
            if let Some(record) = persisted.get(&key) {
                records.push(record.clone());
            } else if let Some(iso) = computed_iso.get(&key) {
                records.push(MeetingOccurrenceRecord {
                    start_time: iso.clone(),
                    state: None,
                    meeting_id: None,
                    recurring_meeting_id,
                });
            }
        }
        Ok(records)
    }

    async fn find_visible_meeting_section(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<MeetingSectionRecord>, RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let visibility = meeting_visibility_clause(viewer, &mut binds);
        let id_ph = next_ph(&mut binds, SqlBind::Int(id));
        let sql = format!(
            "{MEETING_SECTION_SELECT} JOIN projects p ON p.id = ml.project_id WHERE {visibility} AND ml.state <> 4 AND s.id = {id_ph} LIMIT 1"
        );
        let rows = fetch_all_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        match rows.first() {
            Some(row) => Ok(Some(meeting_section_record_from_row(row)?)),
            None => Ok(None),
        }
    }

    async fn list_meeting_sections_for_meeting(
        &self,
        meeting: &MeetingRecord,
    ) -> Result<Vec<MeetingSectionRecord>, RepoError> {
        let sql = format!(
            "{MEETING_SECTION_SELECT} WHERE s.meeting_id = $1 AND s.backlog = false ORDER BY s.position ASC, s.id ASC"
        );
        let rows = fetch_all_bound(&sql, &[SqlBind::Int(meeting.id)], &self.pool)
            .await
            .map_err(repo_error)?;
        let mut records = Vec::with_capacity(rows.len());
        for row in &rows {
            records.push(meeting_section_record_from_row(row)?);
        }
        if let Some(backlog) = self.resolved_backlog_section(meeting).await? {
            records.push(backlog);
        }
        Ok(records)
    }

    async fn find_meeting_section_record(
        &self,
        id: i64,
    ) -> Result<Option<MeetingSectionRecord>, RepoError> {
        let sql = format!("{MEETING_SECTION_SELECT} WHERE s.id = $1 LIMIT 1");
        let rows = fetch_all_bound(&sql, &[SqlBind::Int(id)], &self.pool)
            .await
            .map_err(repo_error)?;
        match rows.first() {
            Some(row) => Ok(Some(meeting_section_record_from_row(row)?)),
            None => Ok(None),
        }
    }

    async fn find_visible_meeting_agenda_item(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<MeetingAgendaItemRecord>, RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let visibility = meeting_visibility_clause(viewer, &mut binds);
        let id_ph = next_ph(&mut binds, SqlBind::Int(id));
        let sql = format!(
            "{MEETING_AGENDA_ITEM_SELECT} JOIN meetings m ON m.id = ai.meeting_id JOIN projects p ON p.id = m.project_id WHERE {visibility} AND m.state <> 4 AND ai.id = {id_ph} LIMIT 1"
        );
        let rows = fetch_all_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        match rows.first() {
            Some(row) => Ok(Some(meeting_agenda_item_record_from_row(row)?)),
            None => Ok(None),
        }
    }

    async fn find_meeting_agenda_item_in_meeting(
        &self,
        meeting: &MeetingRecord,
        item_id: i64,
    ) -> Result<Option<MeetingAgendaItemRecord>, RepoError> {
        let backlog_id = self
            .resolved_backlog_section(meeting)
            .await?
            .map(|section| section.id);
        let mut binds: Vec<SqlBind> = Vec::new();
        let item_ph = next_ph(&mut binds, SqlBind::Int(item_id));
        let meeting_ph = next_ph(&mut binds, SqlBind::Int(meeting.id));
        let condition = match backlog_id {
            Some(backlog_section_id) => {
                let backlog_ph = next_ph(&mut binds, SqlBind::Int(backlog_section_id));
                format!("(ai.meeting_id = {meeting_ph} OR ai.meeting_section_id = {backlog_ph})")
            }
            None => format!("ai.meeting_id = {meeting_ph}"),
        };
        let sql =
            format!("{MEETING_AGENDA_ITEM_SELECT} WHERE ai.id = {item_ph} AND {condition} LIMIT 1");
        let rows = fetch_all_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        match rows.first() {
            Some(row) => Ok(Some(meeting_agenda_item_record_from_row(row)?)),
            None => Ok(None),
        }
    }

    async fn list_meeting_agenda_items_for_meeting(
        &self,
        meeting: &MeetingRecord,
    ) -> Result<Vec<MeetingAgendaItemRecord>, RepoError> {
        let vote_order = if meeting.agenda_sorting_mode == "vote_based" {
            ", vote_score DESC"
        } else {
            ""
        };
        let sql = format!(
            "{MEETING_AGENDA_ITEM_SELECT} JOIN meeting_sections sec ON sec.id = ai.meeting_section_id WHERE ai.meeting_id = $1 AND sec.backlog = false ORDER BY sec.position ASC{vote_order}, ai.position ASC, ai.id ASC"
        );
        let rows = fetch_all_bound(&sql, &[SqlBind::Int(meeting.id)], &self.pool)
            .await
            .map_err(repo_error)?;
        let mut records = Vec::with_capacity(rows.len());
        for row in &rows {
            records.push(meeting_agenda_item_record_from_row(row)?);
        }
        if let Some(backlog) = self.resolved_backlog_section(meeting).await? {
            let sql = format!(
                "{MEETING_AGENDA_ITEM_SELECT} WHERE ai.meeting_section_id = $1 ORDER BY ai.position ASC, ai.id ASC"
            );
            let rows = fetch_all_bound(&sql, &[SqlBind::Int(backlog.id)], &self.pool)
                .await
                .map_err(repo_error)?;
            for row in &rows {
                records.push(meeting_agenda_item_record_from_row(row)?);
            }
        }
        Ok(records)
    }

    async fn list_visible_meeting_agenda_items_by_work_package(
        &self,
        viewer: &UserRecord,
        work_package_id: i64,
    ) -> Result<Vec<MeetingAgendaItemRecord>, RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let visibility = meeting_visibility_clause(viewer, &mut binds);
        let wp_ph = next_ph(&mut binds, SqlBind::Int(work_package_id));
        let sql = format!(
            "{MEETING_AGENDA_ITEM_SELECT} JOIN meetings m ON m.id = ai.meeting_id JOIN projects p ON p.id = m.project_id WHERE {visibility} AND m.state <> 4 AND m.template = false AND (ai.work_package_id = {wp_ph} OR ai.id IN (SELECT o.meeting_agenda_item_id FROM meeting_outcomes o WHERE o.work_package_id = {wp_ph})) ORDER BY m.start_time ASC, ai.id ASC"
        );
        let rows = fetch_all_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let mut records = Vec::with_capacity(rows.len());
        for row in &rows {
            records.push(meeting_agenda_item_record_from_row(row)?);
        }
        Ok(records)
    }

    async fn list_meeting_outcomes_for_item(
        &self,
        item_id: i64,
    ) -> Result<Vec<MeetingOutcomeRecord>, RepoError> {
        let sql = format!(
            "{MEETING_OUTCOME_SELECT} WHERE o.meeting_agenda_item_id = $1 ORDER BY o.id ASC"
        );
        let rows = fetch_all_bound(&sql, &[SqlBind::Int(item_id)], &self.pool)
            .await
            .map_err(repo_error)?;
        let mut records = Vec::with_capacity(rows.len());
        for row in &rows {
            records.push(meeting_outcome_record_from_row(row)?);
        }
        Ok(records)
    }

    async fn find_meeting_outcome_in_item(
        &self,
        item_id: i64,
        outcome_id: i64,
    ) -> Result<Option<MeetingOutcomeRecord>, RepoError> {
        let sql = format!(
            "{MEETING_OUTCOME_SELECT} WHERE o.meeting_agenda_item_id = $1 AND o.id = $2 LIMIT 1"
        );
        let rows = fetch_all_bound(
            &sql,
            &[SqlBind::Int(item_id), SqlBind::Int(outcome_id)],
            &self.pool,
        )
        .await
        .map_err(repo_error)?;
        match rows.first() {
            Some(row) => Ok(Some(meeting_outcome_record_from_row(row)?)),
            None => Ok(None),
        }
    }

    async fn find_visible_meeting_outcome(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<MeetingOutcomeRecord>, RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let visibility = meeting_visibility_clause(viewer, &mut binds);
        let id_ph = next_ph(&mut binds, SqlBind::Int(id));
        let sql = format!(
            "{MEETING_OUTCOME_SELECT} JOIN meetings m ON m.id = ai.meeting_id JOIN projects p ON p.id = m.project_id WHERE {visibility} AND m.state <> 4 AND o.id = {id_ph} LIMIT 1"
        );
        let rows = fetch_all_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        match rows.first() {
            Some(row) => Ok(Some(meeting_outcome_record_from_row(row)?)),
            None => Ok(None),
        }
    }

    async fn list_visible_shares_page(
        &self,
        viewer: &UserRecord,
        filters: &MemberFilterSet,
        orders: &[ListOrder],
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<ShareListRecord>), RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let visibility = if viewer.active_admin() {
            "m.entity_type IS NOT NULL AND m.entity_id IS NOT NULL AND m.project_id IS NOT NULL"
                .to_string()
        } else {
            let uid_ph = next_ph(&mut binds, SqlBind::Int(viewer.id));
            let admin_ph = next_ph(&mut binds, SqlBind::Bool(viewer.active_admin()));
            let anon_ph = next_ph(&mut binds, SqlBind::Bool(viewer.is_anonymous()));
            let project_allowed = format!(
                "(p2.active = true AND EXISTS (SELECT 1 FROM enabled_modules em WHERE em.project_id = p2.id AND em.name = 'work_package_tracking') AND ({admin_ph}::boolean OR ({anon_ph}::boolean AND p2.public = true AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_shared_work_packages' WHERE r.builtin = 2)) OR (NOT {admin_ph}::boolean AND NOT {anon_ph}::boolean AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id WHERE m.user_id = {uid_ph} AND m.project_id = p2.id AND m.entity_type IS NULL AND m.entity_id IS NULL AND rp.permission = 'view_shared_work_packages') OR (p2.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = {uid_ph} AND m2.project_id = p2.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_shared_work_packages' WHERE r.builtin = 1))))))"
            );
            let wp_visible = work_package_visible_exists(&mut binds, viewer, "wp.id");
            format!(
                "(m.entity_type IS NOT NULL AND m.entity_id IS NOT NULL AND m.project_id IS NOT NULL AND m.entity_type = 'WorkPackage' AND m.project_id IN (SELECT p2.id FROM projects p2 WHERE {project_allowed}) AND EXISTS (SELECT 1 FROM work_packages wp WHERE wp.id = m.entity_id AND {wp_visible}))"
            )
        };
        let non_inherited = "EXISTS (SELECT 1 FROM member_roles mr0 WHERE mr0.member_id = m.id AND mr0.inherited_from IS NULL)";
        let mut conditions: Vec<String> = vec![visibility, non_inherited.to_string()];
        apply_member_filter_set(&self.pool, filters, &mut conditions, &mut binds).await?;
        let needs_principal = member_query_needs_principal(filters, orders);
        let principal_join = if needs_principal {
            " JOIN users pu ON pu.id = m.user_id"
        } else {
            ""
        };
        let where_sql = conditions.join(" AND ");
        let count_sql = format!("SELECT COUNT(*) FROM members m{principal_join} WHERE {where_sql}");
        let total = fetch_scalar_i64_bound(&count_sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        if limit <= 0 {
            return Ok((total, Vec::new()));
        }
        let order_sql = member_order_by_sql(orders, &filters.user_format);
        let mut select_binds = binds.clone();
        let limit_ph = next_ph(&mut select_binds, SqlBind::Int(limit));
        let offset_ph = next_ph(&mut select_binds, SqlBind::Int(offset));
        let sql = format!(
            "SELECT m.id, m.project_id, p.name AS project_name, m.entity_id, wp.subject AS entity_title, m.user_id AS principal_id, to_char(m.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(m.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM members m{principal_join} JOIN projects p ON p.id = m.project_id LEFT JOIN work_packages wp ON wp.id = m.entity_id AND m.entity_type = 'WorkPackage' WHERE {where_sql} ORDER BY {order_sql} LIMIT {limit_ph} OFFSET {offset_ph}"
        );
        let rows = fetch_all_bound(&sql, &select_binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let mut records = Vec::with_capacity(rows.len());
        for row in &rows {
            let id: i64 = row.try_get("id").map_err(repo_error)?;
            let role_rows = sqlx::query(
                "SELECT r.id, r.name FROM member_roles mr JOIN roles r ON r.id = mr.role_id WHERE mr.member_id = $1 ORDER BY mr.id ASC",
            )
            .bind(id)
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?;
            let mut roles: Vec<RoleView> = Vec::new();
            for role_row in &role_rows {
                let role = RoleView {
                    id: role_row.try_get("id").map_err(repo_error)?,
                    name: role_row.try_get("name").map_err(repo_error)?,
                };
                if !roles.iter().any(|existing| existing.id == role.id) {
                    roles.push(role);
                }
            }
            records.push(ShareListRecord {
                id,
                project_id: row.try_get("project_id").map_err(repo_error)?,
                project_name: row.try_get("project_name").map_err(repo_error)?,
                entity_id: row.try_get("entity_id").map_err(repo_error)?,
                entity_title: row.try_get("entity_title").map_err(repo_error)?,
                principal_id: row.try_get("principal_id").map_err(repo_error)?,
                roles,
                created_at: row.try_get("created_at_iso").map_err(repo_error)?,
                updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
            });
        }
        Ok((total, records))
    }

    async fn find_visible_share(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<ShareListRecord>, RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let visibility = if viewer.active_admin() {
            "m.entity_type IS NOT NULL AND m.entity_id IS NOT NULL AND m.project_id IS NOT NULL"
                .to_string()
        } else {
            let uid_ph = next_ph(&mut binds, SqlBind::Int(viewer.id));
            let admin_ph = next_ph(&mut binds, SqlBind::Bool(viewer.active_admin()));
            let anon_ph = next_ph(&mut binds, SqlBind::Bool(viewer.is_anonymous()));
            let project_allowed = format!(
                "(p2.active = true AND EXISTS (SELECT 1 FROM enabled_modules em WHERE em.project_id = p2.id AND em.name = 'work_package_tracking') AND ({admin_ph}::boolean OR ({anon_ph}::boolean AND p2.public = true AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_shared_work_packages' WHERE r.builtin = 2)) OR (NOT {admin_ph}::boolean AND NOT {anon_ph}::boolean AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id WHERE m.user_id = {uid_ph} AND m.project_id = p2.id AND m.entity_type IS NULL AND m.entity_id IS NULL AND rp.permission = 'view_shared_work_packages') OR (p2.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = {uid_ph} AND m2.project_id = p2.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_shared_work_packages' WHERE r.builtin = 1))))))"
            );
            let wp_visible = work_package_visible_exists(&mut binds, viewer, "wp.id");
            format!(
                "(m.entity_type IS NOT NULL AND m.entity_id IS NOT NULL AND m.project_id IS NOT NULL AND m.entity_type = 'WorkPackage' AND m.project_id IN (SELECT p2.id FROM projects p2 WHERE {project_allowed}) AND EXISTS (SELECT 1 FROM work_packages wp WHERE wp.id = m.entity_id AND {wp_visible}))"
            )
        };
        let id_ph = next_ph(&mut binds, SqlBind::Int(id));
        let sql = format!(
            "SELECT m.id, m.project_id, p.name AS project_name, m.entity_id, wp.subject AS entity_title, m.user_id AS principal_id, to_char(m.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(m.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM members m JOIN projects p ON p.id = m.project_id LEFT JOIN work_packages wp ON wp.id = m.entity_id AND m.entity_type = 'WorkPackage' WHERE {visibility} AND m.id = {id_ph} LIMIT 1"
        );
        let rows = fetch_all_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        let share_id: i64 = row.try_get("id").map_err(repo_error)?;
        let role_rows = sqlx::query(
            "SELECT r.id, r.name FROM member_roles mr JOIN roles r ON r.id = mr.role_id WHERE mr.member_id = $1 ORDER BY mr.id ASC",
        )
        .bind(share_id)
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        let mut roles: Vec<RoleView> = Vec::new();
        for role_row in &role_rows {
            let role = RoleView {
                id: role_row.try_get("id").map_err(repo_error)?,
                name: role_row.try_get("name").map_err(repo_error)?,
            };
            if !roles.iter().any(|existing| existing.id == role.id) {
                roles.push(role);
            }
        }
        Ok(Some(ShareListRecord {
            id: share_id,
            project_id: row.try_get("project_id").map_err(repo_error)?,
            project_name: row.try_get("project_name").map_err(repo_error)?,
            entity_id: row.try_get("entity_id").map_err(repo_error)?,
            entity_title: row.try_get("entity_title").map_err(repo_error)?,
            principal_id: row.try_get("principal_id").map_err(repo_error)?,
            roles,
            created_at: row.try_get("created_at_iso").map_err(repo_error)?,
            updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
        }))
    }

    async fn user_can_view_time_entry_schema(
        &self,
        viewer: &UserRecord,
    ) -> Result<bool, RepoError> {
        if !viewer.authorizable() {
            return Ok(false);
        }
        if viewer.active_admin() {
            let exists = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'costs' WHERE p.active = true)",
            )
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
            return Ok(exists);
        }
        let inner = "('log_time', 'view_time_entries', 'edit_time_entries')";
        let wp_perms = "('log_own_time', 'edit_own_time_entries')";
        if viewer.is_anonymous() {
            let sql = format!(
                "SELECT EXISTS (SELECT 1 FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'costs' WHERE p.active = true AND p.public = true AND (EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN {inner} WHERE r.builtin = 2) OR (EXISTS (SELECT 1 FROM work_packages wp WHERE wp.project_id = p.id) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN {wp_perms} WHERE r.builtin = 2))))"
            );
            let exists = sqlx::query_scalar::<_, bool>(&sql)
                .fetch_one(&self.pool)
                .await
                .map_err(repo_error)?;
            return Ok(exists);
        }
        let sql = format!(
            "SELECT EXISTS (SELECT 1 FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'costs' WHERE p.active = true AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id WHERE m.user_id = $1 AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL AND rp.permission IN {inner}) OR (p.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = $1 AND m2.project_id = p.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN {inner} WHERE r.builtin = 1)) OR (EXISTS (SELECT 1 FROM work_packages wp WHERE wp.project_id = p.id) AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id WHERE m.user_id = $1 AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL AND rp.permission IN {wp_perms}) OR EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id WHERE m.user_id = $1 AND m.project_id = p.id AND m.entity_type = 'WorkPackage' AND rp.permission IN {wp_perms} AND EXISTS (SELECT 1 FROM work_packages wp2 WHERE wp2.id = m.entity_id AND wp2.project_id = p.id))))))"
        );
        let exists = sqlx::query_scalar::<_, bool>(&sql)
            .bind(viewer.id)
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
        Ok(exists)
    }

    async fn list_projects_visible_with_activated_time_activity(
        &self,
        viewer: &UserRecord,
        activity_id: i64,
        activity_active: bool,
    ) -> Result<Vec<i64>, RepoError> {
        if !viewer.authorizable() {
            return Ok(Vec::new());
        }
        let activated = "((EXISTS (SELECT 1 FROM time_entry_activities_projects tp WHERE tp.project_id = p.id AND tp.activity_id = $1 AND tp.active = true)) OR ($2::boolean AND NOT EXISTS (SELECT 1 FROM time_entry_activities_projects tp2 WHERE tp2.project_id = p.id AND tp2.activity_id = $1)))";
        if viewer.active_admin() {
            let sql = format!(
                "SELECT p.id FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'costs' WHERE p.active = true AND {activated} ORDER BY p.id ASC"
            );
            let rows = sqlx::query(&sql)
                .bind(activity_id)
                .bind(activity_active)
                .fetch_all(&self.pool)
                .await
                .map_err(repo_error)?;
            return rows
                .iter()
                .map(|row| row.try_get::<i64, _>("id").map_err(repo_error))
                .collect();
        }
        if viewer.is_anonymous() {
            let sql = format!(
                "SELECT p.id FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'costs' WHERE p.active = true AND p.public = true AND {activated} AND (EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_time_entries' WHERE r.builtin = 2) OR (EXISTS (SELECT 1 FROM work_packages wp WHERE wp.project_id = p.id) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_own_time_entries' WHERE r.builtin = 2))) ORDER BY p.id ASC"
            );
            let rows = sqlx::query(&sql)
                .bind(activity_id)
                .bind(activity_active)
                .fetch_all(&self.pool)
                .await
                .map_err(repo_error)?;
            return rows
                .iter()
                .map(|row| row.try_get::<i64, _>("id").map_err(repo_error))
                .collect();
        }
        let sql = format!(
            "SELECT p.id FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'costs' WHERE p.active = true AND {activated} AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id WHERE m.user_id = $3 AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL AND rp.permission = 'view_time_entries') OR (p.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = $3 AND m2.project_id = p.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_time_entries' WHERE r.builtin = 1)) OR EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id WHERE m.user_id = $3 AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL AND rp.permission = 'view_own_time_entries') OR EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id WHERE m.user_id = $3 AND m.project_id = p.id AND m.entity_type = 'WorkPackage' AND rp.permission = 'view_own_time_entries')) ORDER BY p.id ASC"
        );
        let rows = sqlx::query(&sql)
            .bind(activity_id)
            .bind(activity_active)
            .bind(viewer.id)
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?;
        rows.iter()
            .map(|row| row.try_get::<i64, _>("id").map_err(repo_error))
            .collect()
    }

    async fn project_enabled_modules(&self, project_id: i64) -> Result<Vec<String>, RepoError> {
        let rows =
            sqlx::query("SELECT name FROM enabled_modules WHERE project_id = $1 ORDER BY name")
                .bind(project_id)
                .fetch_all(&self.pool)
                .await
                .map_err(repo_error)?;
        rows.iter()
            .map(|row| row.try_get::<String, _>("name").map_err(repo_error))
            .collect()
    }

    async fn project_has_active_phase(&self, project_id: i64) -> Result<bool, RepoError> {
        let exists = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM project_phases WHERE project_id = $1 AND active = true)",
        )
        .bind(project_id)
        .fetch_one(&self.pool)
        .await
        .map_err(repo_error)?;
        Ok(exists)
    }

    async fn list_work_package_versions(
        &self,
        work_package_id: i64,
        kind: &str,
    ) -> Result<Vec<VersionRecord>, RepoError> {
        let rows = sqlx::query(
            "SELECT v.id, v.project_id, p.name AS project_name, v.name, COALESCE(v.description, '') AS description, to_char(v.start_date, 'YYYY-MM-DD') AS start_date, to_char(v.effective_date, 'YYYY-MM-DD') AS end_date, v.status, v.sharing, to_char(v.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(v.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM work_package_versions wv JOIN versions v ON v.id = wv.version_id JOIN projects p ON p.id = v.project_id WHERE wv.work_package_id = $1 AND wv.kind::text = $2 ORDER BY wv.id ASC",
        )
        .bind(work_package_id)
        .bind(kind)
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        rows.iter().map(version_record_from_row).collect()
    }

    async fn list_work_package_labels(
        &self,
        work_package_id: i64,
    ) -> Result<Vec<LabelView>, RepoError> {
        let rows = sqlx::query(
            "SELECT l.id, l.name, to_char(l.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(l.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM labelings lb JOIN labels l ON l.id = lb.label_id WHERE lb.labelable_type = 'WorkPackage' AND lb.labelable_id = $1 ORDER BY lb.id ASC",
        )
        .bind(work_package_id)
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        rows.iter().map(label_view_from_row).collect()
    }

    async fn list_relations_for_work_package(
        &self,
        viewer: &UserRecord,
        work_package_id: i64,
    ) -> Result<Vec<RelationRecord>, RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let from_visible = work_package_visible_exists(&mut binds, viewer, "r.from_id");
        let to_visible = work_package_visible_exists(&mut binds, viewer, "r.to_id");
        let wp_ph = next_ph(&mut binds, SqlBind::Int(work_package_id));
        let sql = format!(
            "SELECT r.id, r.from_id::bigint AS from_id, wf.subject AS from_subject, wf.project_id AS from_project_id, r.to_id::bigint AS to_id, wt.subject AS to_subject, r.relation_type, r.lag, r.description FROM relations r JOIN work_packages wf ON wf.id = r.from_id JOIN work_packages wt ON wt.id = r.to_id WHERE (r.from_id::bigint = {wp_ph} OR r.to_id::bigint = {wp_ph}) AND {from_visible} AND {to_visible} ORDER BY r.id ASC"
        );
        let rows = fetch_all_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        rows.iter().map(relation_record_from_row).collect()
    }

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
    ) -> Result<(i64, Vec<UserProfile>), RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let admin_ph = next_ph(&mut binds, SqlBind::Bool(viewer.active_admin()));
        let uid_ph = next_ph(&mut binds, SqlBind::Int(viewer.id));
        let mut conditions = vec![format!(
            "u.\"type\" = 'User' AND u.status <> 5 AND ({admin_ph}::boolean OR u.id = {uid_ph} OR EXISTS (SELECT 1 FROM members m JOIN projects p ON p.id = m.project_id AND p.active = true WHERE m.user_id = u.id AND (p.public = true OR EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = {uid_ph} AND m2.project_id = p.id))) OR EXISTS (SELECT 1 FROM group_users g1 JOIN group_users g2 ON g2.group_id = g1.group_id WHERE g1.user_id = {uid_ph} AND g2.user_id = u.id))"
        )];
        apply_principal_filters(
            filters,
            user_format,
            include_email,
            &mut conditions,
            &mut binds,
        );
        let where_sql = conditions.join(" AND ");
        let count_sql = format!("SELECT COUNT(*) FROM users u WHERE {where_sql}");
        let total = fetch_scalar_i64_bound(&count_sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        if limit <= 0 {
            return Ok((total, Vec::new()));
        }
        let order_sql = principal_order_sql(orders, user_format);
        let mut select_binds = binds.clone();
        let limit_ph = next_ph(&mut select_binds, SqlBind::Int(limit));
        let offset_ph = next_ph(&mut select_binds, SqlBind::Int(offset));
        let sql = format!(
            "SELECT u.id, u.login, u.admin, u.status, u.language, u.firstname, u.lastname, u.mail, u.identity_url, to_char(u.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(u.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM users u WHERE {where_sql} ORDER BY {order_sql} LIMIT {limit_ph} OFFSET {offset_ph}"
        );
        let rows = fetch_all_bound(&sql, &select_binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let mut profiles = Vec::with_capacity(rows.len());
        for row in &rows {
            profiles.push(user_profile_from_row(row)?);
        }
        Ok((total, profiles))
    }

    async fn list_labels_page(
        &self,
        name_filter: Option<&LabelNameFilter>,
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<LabelView>), RepoError> {
        let (total, rows) = if let Some(filter) = name_filter {
            let pattern = format!("%{}%", escape_like(&filter.value));
            let operator_sql = if filter.negated { "NOT ILIKE" } else { "ILIKE" };
            let count_sql = format!("SELECT COUNT(*) FROM labels WHERE name {operator_sql} $1");
            let total = sqlx::query_scalar::<_, i64>(&count_sql)
                .bind(&pattern)
                .fetch_one(&self.pool)
                .await
                .map_err(repo_error)?;
            if limit <= 0 {
                return Ok((total, Vec::new()));
            }
            let rows_sql = format!(
                r#"SELECT id, name, to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at_iso, to_char(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS updated_at_iso FROM labels WHERE name {operator_sql} $1 ORDER BY LOWER(name) ASC, id DESC LIMIT $2 OFFSET $3"#
            );
            let rows = sqlx::query(&rows_sql)
                .bind(&pattern)
                .bind(limit)
                .bind(offset)
                .fetch_all(&self.pool)
                .await
                .map_err(repo_error)?;
            (total, rows)
        } else {
            let total = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM labels")
                .fetch_one(&self.pool)
                .await
                .map_err(repo_error)?;
            if limit <= 0 {
                return Ok((total, Vec::new()));
            }
            let rows = sqlx::query(
                r#"SELECT id, name, to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS created_at_iso, to_char(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS updated_at_iso FROM labels ORDER BY LOWER(name) ASC, id DESC LIMIT $1 OFFSET $2"#,
            )
            .bind(limit)
            .bind(offset)
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?;
            (total, rows)
        };
        let mut labels = Vec::with_capacity(rows.len());
        for row in &rows {
            labels.push(label_view_from_row(row)?);
        }
        Ok((total, labels))
    }

    async fn list_project_labels_page(
        &self,
        project_id: i64,
        name_filter: Option<&LabelNameFilter>,
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<LabelView>), RepoError> {
        let mut filter_sql = String::new();
        let mut count_binds: Vec<SqlBind> = Vec::new();
        if let Some(filter) = name_filter {
            let pattern = format!("%{}%", escape_like(&filter.value));
            let operator_sql = if filter.negated { "NOT ILIKE" } else { "ILIKE" };
            let pattern_ph = next_ph(&mut count_binds, SqlBind::Text(pattern));
            filter_sql = format!("WHERE l.name {operator_sql} {pattern_ph}");
        }
        let count_sql = format!("SELECT COUNT(*) FROM labels l {filter_sql}");
        let total = fetch_scalar_i64_bound(&count_sql, &count_binds, &self.pool)
            .await
            .map_err(repo_error)?;
        if limit <= 0 {
            return Ok((total, Vec::new()));
        }
        let mut binds: Vec<SqlBind> = Vec::new();
        let project_ph = next_ph(&mut binds, SqlBind::Int(project_id));
        let mut select_filter_sql = String::new();
        if let Some(filter) = name_filter {
            let pattern = format!("%{}%", escape_like(&filter.value));
            let operator_sql = if filter.negated { "NOT ILIKE" } else { "ILIKE" };
            let pattern_ph = next_ph(&mut binds, SqlBind::Text(pattern));
            select_filter_sql = format!("WHERE l.name {operator_sql} {pattern_ph}");
        }
        let limit_ph = next_ph(&mut binds, SqlBind::Int(limit));
        let offset_ph = next_ph(&mut binds, SqlBind::Int(offset));
        let sql = format!(
            "SELECT l.id, l.name, to_char(l.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(l.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM labels l {select_filter_sql} ORDER BY EXISTS (SELECT 1 FROM labelings lg JOIN work_packages wp ON wp.id = lg.labelable_id WHERE lg.label_id = l.id AND lg.labelable_type = 'WorkPackage' AND wp.project_id = {project_ph}) DESC, (SELECT COUNT(*) FROM labelings lg2 WHERE lg2.label_id = l.id) DESC, LOWER(l.name) ASC LIMIT {limit_ph} OFFSET {offset_ph}"
        );
        let rows = fetch_all_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let mut labels = Vec::with_capacity(rows.len());
        for row in &rows {
            labels.push(label_view_from_row(row)?);
        }
        Ok((total, labels))
    }

    async fn list_capabilities_page(
        &self,
        viewer: &UserRecord,
        filters: &CapabilityFilterSet,
        actions: &[UserActionDefinition],
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<CapabilityRecord>), RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let capabilities = user_action_capabilities_sql(actions, &mut binds);
        let admin_ph = next_ph(&mut binds, SqlBind::Bool(viewer.active_admin()));
        let uid_ph = next_ph(&mut binds, SqlBind::Int(viewer.id));
        let visibility_sql = format!(
            "({admin_ph}::boolean OR capabilities.context_id IS NULL OR capabilities.context_id IN (SELECT p.id FROM projects p WHERE p.active = true AND (p.public = true OR EXISTS (SELECT 1 FROM members m WHERE m.user_id = {uid_ph} AND m.project_id = p.id)))) AND capabilities.principal_id IN (SELECT u.id FROM users u WHERE u.\"type\" NOT IN ('SystemUser', 'AnonymousUser', 'DeletedUser', 'ServiceAccount') AND u.status IS NOT NULL AND u.status NOT IN (3, 5) AND ({admin_ph}::boolean OR u.id = {uid_ph} OR EXISTS (SELECT 1 FROM members m JOIN projects p ON p.id = m.project_id AND p.active = true WHERE m.user_id = u.id AND (p.public = true OR EXISTS (SELECT 1 FROM members vm WHERE vm.user_id = {uid_ph} AND vm.project_id = p.id))) OR EXISTS (SELECT 1 FROM group_users g1 JOIN group_users g2 ON g2.group_id = g1.group_id WHERE g1.user_id = {uid_ph} AND g2.user_id = u.id) OR EXISTS (SELECT 1 FROM group_users gg WHERE gg.user_id = u.id AND gg.group_id IN (SELECT group_id FROM group_users WHERE user_id = {uid_ph}))))"
        );
        let mut conditions = vec![visibility_sql];
        append_capability_filter_conditions(filters, &mut binds, &mut conditions);
        let where_sql = conditions.join(" AND ");
        let count_sql = format!("SELECT COUNT(*) FROM {capabilities} WHERE {where_sql}");
        let total = fetch_scalar_i64_bound(&count_sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        if limit <= 0 {
            return Ok((total, Vec::new()));
        }
        let mut select_binds = binds.clone();
        let limit_ph = next_ph(&mut select_binds, SqlBind::Int(limit));
        let offset_ph = next_ph(&mut select_binds, SqlBind::Int(offset));
        let sql = format!(
            "SELECT capabilities.action, capabilities.principal_id, capabilities.context_id, contexts.name AS context_name, contexts.workspace_type AS workspace_type, principals.type AS principal_type, principals.firstname AS principal_firstname, principals.lastname AS principal_lastname, principals.login AS principal_login FROM {capabilities} LEFT JOIN users principals ON principals.id = capabilities.principal_id LEFT JOIN projects contexts ON contexts.id = capabilities.context_id WHERE {where_sql} ORDER BY capabilities.action ASC, capabilities.principal_id ASC, capabilities.context_id ASC LIMIT {limit_ph} OFFSET {offset_ph}"
        );
        let rows = fetch_all_bound(&sql, &select_binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let mut records = Vec::with_capacity(rows.len());
        for row in &rows {
            let action: String = row.try_get("action").map_err(repo_error)?;
            let principal_id: i64 = row.try_get("principal_id").map_err(repo_error)?;
            let context_id: Option<i64> = row.try_get("context_id").map_err(repo_error)?;
            let context_name: Option<String> = row.try_get("context_name").map_err(repo_error)?;
            let workspace_type: Option<String> =
                row.try_get("workspace_type").map_err(repo_error)?;
            let principal_type: Option<String> =
                row.try_get("principal_type").map_err(repo_error)?;
            let principal_firstname: Option<String> =
                row.try_get("principal_firstname").map_err(repo_error)?;
            let principal_lastname: Option<String> =
                row.try_get("principal_lastname").map_err(repo_error)?;
            let principal_login: Option<String> =
                row.try_get("principal_login").map_err(repo_error)?;
            records.push(CapabilityRecord {
                action,
                principal_id,
                context_id,
                context_name,
                workspace_type,
                principal_type: principal_type.unwrap_or_default(),
                principal_firstname: principal_firstname.unwrap_or_default(),
                principal_lastname: principal_lastname.unwrap_or_default(),
                principal_login: principal_login.unwrap_or_default(),
            });
        }
        Ok((total, records))
    }

    async fn visible_project_member_user_ids(
        &self,
        viewer: &UserRecord,
    ) -> Result<Vec<i64>, RepoError> {
        let rows = if viewer.active_admin() {
            sqlx::query(
                "SELECT DISTINCT m.user_id FROM members m JOIN projects p ON p.id = m.project_id WHERE p.active = true ORDER BY m.user_id ASC",
            )
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?
        } else {
            sqlx::query(
                "SELECT DISTINCT m.user_id FROM members m JOIN projects p ON p.id = m.project_id WHERE p.active = true AND (p.public = true OR EXISTS (SELECT 1 FROM members vm WHERE vm.user_id = $1 AND vm.project_id = p.id)) ORDER BY m.user_id ASC",
            )
            .bind(viewer.id)
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?
        };
        let mut ids = Vec::with_capacity(rows.len());
        for row in &rows {
            ids.push(row.try_get("user_id").map_err(repo_error)?);
        }
        Ok(ids)
    }

    async fn visible_principal_ids(&self, viewer: &UserRecord) -> Result<Vec<i64>, RepoError> {
        let rows = if viewer.active_admin() {
            sqlx::query("SELECT id FROM users WHERE status <> 5 ORDER BY id ASC")
                .fetch_all(&self.pool)
                .await
                .map_err(repo_error)?
        } else {
            sqlx::query(
                "SELECT DISTINCT u.id FROM users u WHERE u.status <> 5 AND (u.id = $1 OR EXISTS (SELECT 1 FROM members m WHERE m.user_id = u.id AND m.project_id IN (SELECT p.id FROM projects p WHERE p.active = true AND (p.public = true OR EXISTS (SELECT 1 FROM members vm WHERE vm.user_id = $1 AND vm.project_id = p.id)))) OR EXISTS (SELECT 1 FROM group_users g1 JOIN group_users g2 ON g2.group_id = g1.group_id WHERE g1.user_id = $1 AND g2.user_id = u.id) OR EXISTS (SELECT 1 FROM group_users gg WHERE gg.user_id = u.id AND gg.group_id IN (SELECT group_id FROM group_users WHERE user_id = $1))) ORDER BY u.id ASC",
            )
            .bind(viewer.id)
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?
        };
        let mut ids = Vec::with_capacity(rows.len());
        for row in &rows {
            ids.push(row.try_get("id").map_err(repo_error)?);
        }
        Ok(ids)
    }

    async fn shared_time_entry_activity_ids(&self) -> Result<Vec<i64>, RepoError> {
        let rows = sqlx::query(
            "SELECT id FROM enumerations WHERE type = 'TimeEntryActivity' AND project_id IS NULL ORDER BY id ASC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        let mut ids = Vec::with_capacity(rows.len());
        for row in &rows {
            ids.push(row.try_get("id").map_err(repo_error)?);
        }
        Ok(ids)
    }

    async fn find_label(&self, id: i64) -> Result<Option<LabelView>, RepoError> {
        let row = sqlx::query(
            "SELECT id, name, to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM labels WHERE id = $1 LIMIT 1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(repo_error)?;
        row.as_ref().map(label_view_from_row).transpose()
    }

    async fn find_visible_relation(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<RelationRecord>, RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let id_ph = next_ph(&mut binds, SqlBind::Int(id));
        let from_visible = work_package_visible_exists(&mut binds, viewer, "r.from_id");
        let to_visible = work_package_visible_exists(&mut binds, viewer, "r.to_id");
        let sql = format!(
            "SELECT r.id, r.from_id::bigint AS from_id, wf.subject AS from_subject, wf.project_id AS from_project_id, r.to_id::bigint AS to_id, wt.subject AS to_subject, r.relation_type, r.lag, r.description FROM relations r JOIN work_packages wf ON wf.id = r.from_id JOIN work_packages wt ON wt.id = r.to_id WHERE r.id = {id_ph} AND {from_visible} AND {to_visible} LIMIT 1"
        );
        let row = fetch_optional_bound(&sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        row.as_ref().map(relation_record_from_row).transpose()
    }

    async fn list_relations_page(
        &self,
        viewer: &UserRecord,
        filters: &RelationFilterSet,
        orders: &[ListOrder],
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<RelationRecord>), RepoError> {
        let mut binds: Vec<SqlBind> = Vec::new();
        let from_visible = work_package_visible_exists(&mut binds, viewer, "r.from_id");
        let to_visible = work_package_visible_exists(&mut binds, viewer, "r.to_id");
        let mut conditions: Vec<String> = vec![from_visible, to_visible];
        if let Some(filter) = &filters.involved {
            match filter {
                RelationIdFilter::Equals(ids) => {
                    if ids.is_empty() {
                        conditions.push("1 = 0".to_string());
                    } else {
                        let placeholders: Vec<String> = ids
                            .iter()
                            .map(|id| next_ph(&mut binds, SqlBind::Int(*id)))
                            .collect();
                        let list = placeholders.join(", ");
                        conditions.push(format!("(r.from_id IN ({list}) OR r.to_id IN ({list}))"));
                    }
                }
                RelationIdFilter::NotEquals(ids) => {
                    if !ids.is_empty() {
                        let placeholders: Vec<String> = ids
                            .iter()
                            .map(|id| next_ph(&mut binds, SqlBind::Int(*id)))
                            .collect();
                        let list = placeholders.join(", ");
                        conditions.push(format!(
                            "(r.from_id NOT IN ({list}) AND r.to_id NOT IN ({list}))"
                        ));
                    }
                }
            }
        }
        if let Some(filter) = &filters.from {
            match filter {
                RelationIdFilter::Equals(ids) => {
                    if ids.is_empty() {
                        conditions.push("1 = 0".to_string());
                    } else {
                        let placeholders: Vec<String> = ids
                            .iter()
                            .map(|id| next_ph(&mut binds, SqlBind::Int(*id)))
                            .collect();
                        conditions.push(format!("r.from_id IN ({})", placeholders.join(", ")));
                    }
                }
                RelationIdFilter::NotEquals(ids) => {
                    if !ids.is_empty() {
                        let placeholders: Vec<String> = ids
                            .iter()
                            .map(|id| next_ph(&mut binds, SqlBind::Int(*id)))
                            .collect();
                        conditions.push(format!("r.from_id NOT IN ({})", placeholders.join(", ")));
                    }
                }
            }
        }
        if let Some(filter) = &filters.to {
            match filter {
                RelationIdFilter::Equals(ids) => {
                    if ids.is_empty() {
                        conditions.push("1 = 0".to_string());
                    } else {
                        let placeholders: Vec<String> = ids
                            .iter()
                            .map(|id| next_ph(&mut binds, SqlBind::Int(*id)))
                            .collect();
                        conditions.push(format!("r.to_id IN ({})", placeholders.join(", ")));
                    }
                }
                RelationIdFilter::NotEquals(ids) => {
                    if !ids.is_empty() {
                        let placeholders: Vec<String> = ids
                            .iter()
                            .map(|id| next_ph(&mut binds, SqlBind::Int(*id)))
                            .collect();
                        conditions.push(format!("r.to_id NOT IN ({})", placeholders.join(", ")));
                    }
                }
            }
        }
        if let Some(filter) = &filters.relation_type {
            match filter {
                RelationTypeFilter::Equals(values) => {
                    if values.is_empty() {
                        conditions.push("1 = 0".to_string());
                    } else {
                        let placeholders: Vec<String> = values
                            .iter()
                            .map(|value| next_ph(&mut binds, SqlBind::Text(value.clone())))
                            .collect();
                        conditions
                            .push(format!("r.relation_type IN ({})", placeholders.join(", ")));
                    }
                }
                RelationTypeFilter::NotEquals(values) => {
                    if !values.is_empty() {
                        let placeholders: Vec<String> = values
                            .iter()
                            .map(|value| next_ph(&mut binds, SqlBind::Text(value.clone())))
                            .collect();
                        conditions.push(format!(
                            "r.relation_type NOT IN ({})",
                            placeholders.join(", ")
                        ));
                    }
                }
            }
        }
        let where_sql = conditions.join(" AND ");
        let count_sql = format!("SELECT COUNT(*) FROM relations r WHERE {where_sql}");
        let total = fetch_scalar_i64_bound(&count_sql, &binds, &self.pool)
            .await
            .map_err(repo_error)?;
        if limit <= 0 {
            return Ok((total, Vec::new()));
        }
        let order_sql = order_by_sql(orders, "r");
        let mut select_binds = binds.clone();
        let limit_ph = next_ph(&mut select_binds, SqlBind::Int(limit));
        let offset_ph = next_ph(&mut select_binds, SqlBind::Int(offset));
        let sql = format!(
            "SELECT r.id, r.from_id::bigint AS from_id, wf.subject AS from_subject, wf.project_id AS from_project_id, r.to_id::bigint AS to_id, wt.subject AS to_subject, r.relation_type, r.lag, r.description FROM relations r JOIN work_packages wf ON wf.id = r.from_id JOIN work_packages wt ON wt.id = r.to_id WHERE {where_sql} ORDER BY {order_sql} LIMIT {limit_ph} OFFSET {offset_ph}"
        );
        let rows = fetch_all_bound(&sql, &select_binds, &self.pool)
            .await
            .map_err(repo_error)?;
        let mut records = Vec::with_capacity(rows.len());
        for row in &rows {
            records.push(relation_record_from_row(row)?);
        }
        Ok((total, records))
    }

    async fn find_oauth_application(
        &self,
        id: i64,
    ) -> Result<Option<OAuthApplicationRecord>, RepoError> {
        let row = sqlx::query(
            "SELECT id, name, uid, confidential, COALESCE(scopes, '') AS scopes, COALESCE(redirect_uri, '') AS redirect_uri, owner_type, owner_id, (SELECT u.\"type\" FROM users u WHERE u.id = oauth_applications.owner_id) AS owner_user_type, integration_type, integration_id, to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM oauth_applications WHERE id = $1 LIMIT 1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(repo_error)?;
        match row {
            None => Ok(None),
            Some(row) => Ok(Some(OAuthApplicationRecord {
                id: row.try_get("id").map_err(repo_error)?,
                name: row.try_get("name").map_err(repo_error)?,
                uid: row.try_get("uid").map_err(repo_error)?,
                confidential: row.try_get("confidential").map_err(repo_error)?,
                scopes: row.try_get("scopes").map_err(repo_error)?,
                redirect_uri: row.try_get("redirect_uri").map_err(repo_error)?,
                owner_type: row.try_get("owner_type").map_err(repo_error)?,
                owner_id: row.try_get("owner_id").map_err(repo_error)?,
                owner_user_type: row.try_get("owner_user_type").map_err(repo_error)?,
                integration_type: row.try_get("integration_type").map_err(repo_error)?,
                integration_id: row.try_get("integration_id").map_err(repo_error)?,
                created_at: row.try_get("created_at_iso").map_err(repo_error)?,
                updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
            })),
        }
    }

    async fn list_visible_help_texts(
        &self,
        viewer: &UserRecord,
    ) -> Result<Vec<HelpTextRecord>, RepoError> {
        let visibility = help_text_visibility_sql(viewer);
        let sql = format!(
            "SELECT id, attribute_name, caption, \"type\", help_text FROM attribute_help_texts WHERE {visibility} ORDER BY id ASC"
        );
        let rows = sqlx::query(&sql)
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?;
        rows.iter().map(help_text_from_row).collect()
    }

    async fn find_visible_help_text(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<HelpTextRecord>, RepoError> {
        let visibility = help_text_visibility_sql(viewer);
        let sql = format!(
            "SELECT id, attribute_name, caption, \"type\", help_text FROM attribute_help_texts WHERE id = $1 AND ({visibility}) LIMIT 1"
        );
        let row = sqlx::query(&sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        row.as_ref().map(help_text_from_row).transpose()
    }

    async fn configuration_settings(&self) -> Result<ConfigurationSettingsRecord, RepoError> {
        let rows = sqlx::query(
            "SELECT name, value FROM settings WHERE name IN ('attachment_max_size', 'apiv3_max_page_size', 'per_page_options', 'date_format', 'duration_format', 'time_format', 'user_default_timezone', 'start_of_week', 'hours_per_day', 'days_per_month', 'allowed_link_protocols')",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        let mut map = std::collections::HashMap::new();
        for row in rows {
            let name: String = row.try_get("name").map_err(repo_error)?;
            let value: Option<String> = row.try_get("value").map_err(repo_error)?;
            if let Some(value) = value {
                map.insert(name, unquote_setting(&value));
            }
        }
        let nonempty = |name: &str| -> Option<String> {
            map.get(name)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let parse_i64 = |name: &str, default: i64| -> i64 {
            map.get(name)
                .and_then(|value| value.trim().parse::<i64>().ok())
                .unwrap_or(default)
        };
        let attachment_kb = parse_i64("attachment_max_size", 5120);
        let per_page_options: Vec<i64> = map
            .get("per_page_options")
            .map(|value| {
                value
                    .split(',')
                    .filter_map(|part| part.trim().parse::<i64>().ok())
                    .collect()
            })
            .filter(|items: &Vec<i64>| !items.is_empty())
            .unwrap_or_else(|| vec![20, 100]);
        let allowed_link_protocols: Vec<String> = map
            .get("allowed_link_protocols")
            .and_then(|value| serde_json::from_str::<Vec<String>>(value.trim()).ok())
            .filter(|items| !items.is_empty())
            .unwrap_or_else(|| {
                vec![
                    "http".to_string(),
                    "https".to_string(),
                    "mailto".to_string(),
                ]
            });
        Ok(ConfigurationSettingsRecord {
            maximum_attachment_file_size: attachment_kb * 1024,
            maximum_api_v3_page_size: parse_i64("apiv3_max_page_size", 1000),
            per_page_options,
            date_format: nonempty("date_format"),
            duration_format: Some(
                nonempty("duration_format").unwrap_or_else(|| "hours_only".to_string()),
            ),
            time_format: nonempty("time_format"),
            user_default_timezone: nonempty("user_default_timezone"),
            start_of_week: nonempty("start_of_week").and_then(|value| value.parse::<i64>().ok()),
            hours_per_day: parse_i64("hours_per_day", 8),
            days_per_month: parse_i64("days_per_month", 20),
            allowed_link_protocols,
        })
    }

    async fn list_user_working_hours(
        &self,
        user_id: i64,
    ) -> Result<Vec<UserWorkingHoursRecord>, RepoError> {
        let rows = sqlx::query(
            "SELECT id, user_id, to_char(valid_from, 'YYYY-MM-DD') AS valid_from, monday, tuesday, wednesday, thursday, friday, saturday, sunday, availability_factor FROM user_working_hours WHERE user_id = $1 ORDER BY valid_from DESC, id ASC",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        let mut records = Vec::with_capacity(rows.len());
        for row in &rows {
            records.push(UserWorkingHoursRecord {
                id: row.try_get("id").map_err(repo_error)?,
                user_id: row.try_get("user_id").map_err(repo_error)?,
                valid_from: row.try_get("valid_from").map_err(repo_error)?,
                monday: row.try_get("monday").map_err(repo_error)?,
                tuesday: row.try_get("tuesday").map_err(repo_error)?,
                wednesday: row.try_get("wednesday").map_err(repo_error)?,
                thursday: row.try_get("thursday").map_err(repo_error)?,
                friday: row.try_get("friday").map_err(repo_error)?,
                saturday: row.try_get("saturday").map_err(repo_error)?,
                sunday: row.try_get("sunday").map_err(repo_error)?,
                availability_factor: row.try_get("availability_factor").map_err(repo_error)?,
            });
        }
        Ok(records)
    }

    async fn list_user_non_working_times(
        &self,
        user_id: i64,
        year: Option<i32>,
    ) -> Result<Vec<UserNonWorkingTimeRecord>, RepoError> {
        let rows = sqlx::query(
            "SELECT t.id, t.user_id, to_char(t.start_date, 'YYYY-MM-DD') AS start_date, to_char(t.end_date, 'YYYY-MM-DD') AS end_date FROM user_non_working_times t, (SELECT COALESCE($2::integer, EXTRACT(YEAR FROM CURRENT_DATE)::integer) AS year) y WHERE t.user_id = $1 AND t.start_date <= make_date(y.year, 12, 31) AND t.end_date >= make_date(y.year, 1, 1) ORDER BY t.start_date ASC, t.id ASC",
        )
        .bind(user_id)
        .bind(year)
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        let mut records = Vec::with_capacity(rows.len());
        for row in &rows {
            records.push(UserNonWorkingTimeRecord {
                id: row.try_get("id").map_err(repo_error)?,
                user_id: row.try_get("user_id").map_err(repo_error)?,
                start_date: row.try_get("start_date").map_err(repo_error)?,
                end_date: row.try_get("end_date").map_err(repo_error)?,
            });
        }
        Ok(records)
    }

    async fn find_query_record(&self, id: i64) -> Result<Option<QueryRecord>, RepoError> {
        let row = sqlx::query(
            "SELECT q.id, q.project_id, p.name AS project_title, p.identifier AS project_identifier, q.user_id, q.name, COALESCE(q.filters, '') AS filters, q.public, q.starred, q.include_subprojects, q.display_sums, q.timeline_visible, q.show_hierarchies, q.timeline_zoom_level, q.timeline_labels, q.highlighting_mode, q.highlighted_attributes, COALESCE(q.column_names, '') AS column_names, COALESCE(q.sort_criteria, '') AS sort_criteria, q.group_by, to_char(q.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(q.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso, q.timestamps, EXISTS (SELECT 1 FROM views v WHERE v.query_id = q.id) AS has_views FROM queries q LEFT JOIN projects p ON p.id = q.project_id WHERE q.id = $1 LIMIT 1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(repo_error)?;
        match row {
            None => Ok(None),
            Some(row) => Ok(Some(QueryRecord {
                id: row.try_get("id").map_err(repo_error)?,
                project_id: row.try_get("project_id").map_err(repo_error)?,
                project_title: row.try_get("project_title").map_err(repo_error)?,
                project_identifier: row.try_get("project_identifier").map_err(repo_error)?,
                user_id: row.try_get("user_id").map_err(repo_error)?,
                name: row.try_get("name").map_err(repo_error)?,
                filters: row.try_get("filters").map_err(repo_error)?,
                public: row.try_get("public").map_err(repo_error)?,
                starred: row.try_get("starred").map_err(repo_error)?,
                include_subprojects: row.try_get("include_subprojects").map_err(repo_error)?,
                display_sums: row.try_get("display_sums").map_err(repo_error)?,
                timeline_visible: row.try_get("timeline_visible").map_err(repo_error)?,
                show_hierarchies: row.try_get("show_hierarchies").map_err(repo_error)?,
                timeline_zoom_level: row.try_get("timeline_zoom_level").map_err(repo_error)?,
                timeline_labels: row.try_get("timeline_labels").map_err(repo_error)?,
                highlighting_mode: row.try_get("highlighting_mode").map_err(repo_error)?,
                highlighted_attributes: row
                    .try_get("highlighted_attributes")
                    .map_err(repo_error)?,
                column_names: row.try_get("column_names").map_err(repo_error)?,
                sort_criteria: row.try_get("sort_criteria").map_err(repo_error)?,
                group_by: row.try_get("group_by").map_err(repo_error)?,
                created_at: row.try_get("created_at_iso").map_err(repo_error)?,
                updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
                timestamps: row.try_get("timestamps").map_err(repo_error)?,
                has_views: row.try_get("has_views").map_err(repo_error)?,
            })),
        }
    }

    async fn list_visible_queries(
        &self,
        viewer: &UserRecord,
        filters: &QueryListFilters,
    ) -> Result<Vec<QueryRecord>, RepoError> {
        let columns = "q.id, q.project_id, p.name AS project_title, p.identifier AS project_identifier, q.user_id, q.name, COALESCE(q.filters, '') AS filters, q.public, q.starred, q.include_subprojects, q.display_sums, q.timeline_visible, q.show_hierarchies, q.timeline_zoom_level, q.timeline_labels, q.highlighting_mode, q.highlighted_attributes, COALESCE(q.column_names, '') AS column_names, COALESCE(q.sort_criteria, '') AS sort_criteria, q.group_by, to_char(q.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(q.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso, q.timestamps, EXISTS (SELECT 1 FROM views v WHERE v.query_id = q.id) AS has_views";
        let rows = if viewer.active_admin() {
            let mut binds: Vec<SqlBind> = Vec::new();
            let filter_conditions = query_list_filter_conditions(filters, &mut binds);
            let where_clause = if filter_conditions.is_empty() {
                String::new()
            } else {
                format!(" WHERE {}", filter_conditions.join(" AND "))
            };
            let sql = format!(
                "SELECT {columns} FROM queries q LEFT JOIN projects p ON p.id = q.project_id{where_clause} ORDER BY q.id DESC"
            );
            fetch_all_bound(&sql, &binds, &self.pool)
                .await
                .map_err(repo_error)?
        } else {
            let mut binds: Vec<SqlBind> = Vec::new();
            let visibility =
                project_permission_visibility_clause(&mut binds, viewer, "view_work_packages");
            let uid_ph = next_ph(&mut binds, SqlBind::Int(viewer.id));
            let any_project = self
                .user_has_view_work_packages_in_any_project(viewer)
                .await?;
            let any_ph = next_ph(&mut binds, SqlBind::Bool(any_project));
            let filter_conditions = query_list_filter_conditions(filters, &mut binds);
            let filter_sql = if filter_conditions.is_empty() {
                String::new()
            } else {
                format!(" AND ({})", filter_conditions.join(" AND "))
            };
            let sql = format!(
                "SELECT {columns} FROM queries q LEFT JOIN projects p ON p.id = q.project_id WHERE ((((q.user_id = {uid_ph} OR q.public = true) AND q.project_id IS NOT NULL AND EXISTS (SELECT 1 FROM projects p WHERE p.id = q.project_id AND {visibility}))) OR ({any_ph}::boolean AND q.project_id IS NULL AND (q.public = true OR q.user_id = {uid_ph}))){filter_sql} ORDER BY q.id DESC"
            );
            fetch_all_bound(&sql, &binds, &self.pool)
                .await
                .map_err(repo_error)?
        };
        let mut records = Vec::with_capacity(rows.len());
        for row in &rows {
            records.push(QueryRecord {
                id: row.try_get("id").map_err(repo_error)?,
                project_id: row.try_get("project_id").map_err(repo_error)?,
                project_title: row.try_get("project_title").map_err(repo_error)?,
                project_identifier: row.try_get("project_identifier").map_err(repo_error)?,
                user_id: row.try_get("user_id").map_err(repo_error)?,
                name: row.try_get("name").map_err(repo_error)?,
                filters: row.try_get("filters").map_err(repo_error)?,
                public: row.try_get("public").map_err(repo_error)?,
                starred: row.try_get("starred").map_err(repo_error)?,
                include_subprojects: row.try_get("include_subprojects").map_err(repo_error)?,
                display_sums: row.try_get("display_sums").map_err(repo_error)?,
                timeline_visible: row.try_get("timeline_visible").map_err(repo_error)?,
                show_hierarchies: row.try_get("show_hierarchies").map_err(repo_error)?,
                timeline_zoom_level: row.try_get("timeline_zoom_level").map_err(repo_error)?,
                timeline_labels: row.try_get("timeline_labels").map_err(repo_error)?,
                highlighting_mode: row.try_get("highlighting_mode").map_err(repo_error)?,
                highlighted_attributes: row
                    .try_get("highlighted_attributes")
                    .map_err(repo_error)?,
                column_names: row.try_get("column_names").map_err(repo_error)?,
                sort_criteria: row.try_get("sort_criteria").map_err(repo_error)?,
                group_by: row.try_get("group_by").map_err(repo_error)?,
                created_at: row.try_get("created_at_iso").map_err(repo_error)?,
                updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
                timestamps: row.try_get("timestamps").map_err(repo_error)?,
                has_views: row.try_get("has_views").map_err(repo_error)?,
            });
        }
        Ok(records)
    }

    async fn user_preferences_record(
        &self,
        user_id: i64,
    ) -> Result<UserPreferencesRecord, RepoError> {
        let settings_row = sqlx::query(
            "SELECT COALESCE(settings, '{}'::jsonb) AS settings FROM user_preferences WHERE user_id = $1 LIMIT 1",
        )
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(repo_error)?;
        let settings: serde_json::Value = match settings_row {
            Some(row) => row.try_get("settings").map_err(repo_error)?,
            None => serde_json::json!({}),
        };
        let rows = sqlx::query(
            "SELECT project_id, watched, assignee, responsible, mentioned, shared, work_package_created, work_package_commented, work_package_processed, work_package_prioritized, work_package_scheduled, start_date, due_date, overdue, news_added, news_commented, document_added, forum_messages, wiki_page_added, wiki_page_updated, membership_added, membership_updated FROM notification_settings WHERE user_id = $1 ORDER BY id ASC",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        let mut notifications = Vec::new();
        for row in rows {
            notifications.push(NotificationSettingRecord {
                watched: row.try_get("watched").map_err(repo_error)?,
                assignee: row.try_get("assignee").map_err(repo_error)?,
                responsible: row.try_get("responsible").map_err(repo_error)?,
                mentioned: row.try_get("mentioned").map_err(repo_error)?,
                shared: row.try_get("shared").map_err(repo_error)?,
                work_package_created: row.try_get("work_package_created").map_err(repo_error)?,
                work_package_commented: row
                    .try_get("work_package_commented")
                    .map_err(repo_error)?,
                work_package_processed: row
                    .try_get("work_package_processed")
                    .map_err(repo_error)?,
                work_package_prioritized: row
                    .try_get("work_package_prioritized")
                    .map_err(repo_error)?,
                work_package_scheduled: row
                    .try_get("work_package_scheduled")
                    .map_err(repo_error)?,
                start_date: row.try_get("start_date").map_err(repo_error)?,
                due_date: row.try_get("due_date").map_err(repo_error)?,
                overdue: row.try_get("overdue").map_err(repo_error)?,
                news_added: row.try_get("news_added").map_err(repo_error)?,
                news_commented: row.try_get("news_commented").map_err(repo_error)?,
                document_added: row.try_get("document_added").map_err(repo_error)?,
                forum_messages: row.try_get("forum_messages").map_err(repo_error)?,
                wiki_page_added: row.try_get("wiki_page_added").map_err(repo_error)?,
                wiki_page_updated: row.try_get("wiki_page_updated").map_err(repo_error)?,
                membership_added: row.try_get("membership_added").map_err(repo_error)?,
                membership_updated: row.try_get("membership_updated").map_err(repo_error)?,
                project_id: row.try_get("project_id").map_err(repo_error)?,
            });
        }
        Ok(UserPreferencesRecord {
            settings,
            notifications,
        })
    }
}
