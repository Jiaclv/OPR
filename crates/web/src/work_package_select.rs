use oprs_application::{
    ActionView, ProjectDetailView, ProjectListView, UserView, WorkPackageCollectionView,
    WorkPackageView,
};
use oprs_domain::ApiError;

use super::{
    build_work_package_collection_params_with_select, encode_query_component, percent_decode_form,
};

const ROOT_VALID_SELECTS: [&str; 11] = [
    "self",
    "jumpTo",
    "changeSize",
    "previousByOffset",
    "nextByOffset",
    "_type",
    "count",
    "total",
    "pageSize",
    "offset",
    "*",
];

const ELEMENT_VALID_SELECTS: [&str; 15] = [
    "self",
    "project",
    "status",
    "type",
    "author",
    "assignee",
    "responsible",
    "_type",
    "id",
    "displayId",
    "subject",
    "startDate",
    "dueDate",
    "date",
    "*",
];

const USER_ELEMENT_VALID_SELECTS: [&str; 8] = [
    "self",
    "_type",
    "id",
    "name",
    "email",
    "firstname",
    "lastname",
    "*",
];

const PRINCIPAL_ELEMENT_VALID_SELECTS: [&str; 6] = ["self", "_type", "id", "name", "email", "*"];

const ACTION_ELEMENT_VALID_SELECTS: [&str; 4] = ["self", "_type", "id", "*"];

const PROJECT_ELEMENT_VALID_SELECTS: [&str; 9] = [
    "self",
    "ancestors",
    "_type",
    "id",
    "name",
    "identifier",
    "active",
    "public",
    "*",
];

#[derive(Debug, Clone, Default)]
struct SelectNode {
    children: Vec<(String, SelectNode)>,
}

impl SelectNode {
    fn child_mut(&mut self, key: &str) -> &mut SelectNode {
        if let Some(index) = self
            .children
            .iter()
            .position(|(existing, _)| existing == key)
        {
            return &mut self.children[index].1;
        }
        self.children.push((key.to_string(), SelectNode::default()));
        &mut self.children.last_mut().expect("just pushed").1
    }
}

fn ruby_split(value: &str, separator: char) -> Vec<&str> {
    if value.is_empty() {
        return Vec::new();
    }
    let mut parts: Vec<&str> = value.split(separator).collect();
    while matches!(parts.last(), Some(part) if part.is_empty()) {
        parts.pop();
    }
    parts
}

pub(crate) fn extract_sql_index_select_param(
    raw_query: Option<&str>,
) -> Result<Option<String>, ApiError> {
    let mut select_state: Option<Option<String>> = None;
    let mut bracketed = false;
    for pair in raw_query
        .unwrap_or("")
        .split('&')
        .filter(|part| !part.is_empty())
    {
        let (key_raw, value_raw) = match pair.split_once('=') {
            Some((key, value)) => (key, Some(value)),
            None => (pair, None),
        };
        let key = percent_decode_form(key_raw);
        if key == "select" {
            select_state = Some(value_raw.map(percent_decode_form));
            bracketed = false;
        } else if key.starts_with("select[") {
            bracketed = true;
        }
    }
    if bracketed {
        return Err(ApiError::internal());
    }
    match select_state {
        None => Ok(None),
        Some(None) => Ok(Some("*,elements/*".to_string())),
        Some(Some(value)) => Ok(Some(value)),
    }
}

pub(crate) fn extract_select_param(raw_query: Option<&str>) -> Result<Option<String>, ApiError> {
    let mut select: Option<String> = None;
    let mut bracketed = false;
    for pair in raw_query
        .unwrap_or("")
        .split('&')
        .filter(|part| !part.is_empty())
    {
        let (key_raw, value_raw) = match pair.split_once('=') {
            Some((key, value)) => (key, Some(value)),
            None => (pair, None),
        };
        let key = percent_decode_form(key_raw);
        if key == "select" {
            select = value_raw.map(percent_decode_form);
            bracketed = false;
        } else if key.starts_with("select[") {
            bracketed = true;
        }
    }
    if bracketed {
        return Err(ApiError::internal());
    }
    Ok(select)
}

fn parse_select_tree(raw: &str) -> SelectNode {
    let value = raw.strip_prefix('[').unwrap_or(raw);
    let value = value.strip_suffix(']').unwrap_or(value);
    let mut root = SelectNode::default();
    for raw_path in ruby_split(value, ',') {
        let trimmed = raw_path.trim();
        let cleaned: String = trimmed
            .chars()
            .filter(|ch| *ch != '"' && *ch != '\'')
            .collect();
        let segments = ruby_split(&cleaned, '/');
        if segments.is_empty() {
            continue;
        }
        let mut node = &mut root;
        for segment in segments {
            node = node.child_mut(segment);
        }
    }
    root
}

fn flatten_select_href(node: &SelectNode, prefix: Option<&str>, out: &mut Vec<String>) {
    for (key, child) in &node.children {
        let full = match prefix {
            Some(prefix) => format!("{prefix}/{key}"),
            None => key.clone(),
        };
        if child.children.is_empty() {
            out.push(full);
        } else {
            flatten_select_href(child, Some(&full), out);
        }
    }
}

fn normalized_select_href(root: &SelectNode) -> String {
    let mut paths = Vec::new();
    flatten_select_href(root, None, &mut paths);
    paths.join(",")
}

fn only_total_selected(root: &SelectNode) -> bool {
    root.children.len() == 1
        && root.children[0].0 == "total"
        && root.children[0].1.children.is_empty()
}

fn cleaned_select_keys(node: &SelectNode) -> Vec<&str> {
    node.children
        .iter()
        .filter(|(_, child)| child.children.is_empty())
        .map(|(key, _)| key.as_str())
        .collect()
}

fn ensure_valid_selects(keys: &[&str], valid: &[&str]) -> Result<(), ApiError> {
    let invalid: Vec<&str> = keys
        .iter()
        .copied()
        .filter(|key| !valid.contains(key))
        .collect();
    if invalid.is_empty() {
        return Ok(());
    }
    Err(ApiError::invalid_signal(format!(
        "The requested select of {} is not supported. Supported selects are {}.",
        invalid.join(", "),
        valid.join(", ")
    )))
}

enum JsonbValue {
    Null,
    Bool(bool),
    Number(i64),
    String(String),
    Array(Vec<JsonbValue>),
    Object(Vec<(String, JsonbValue)>),
}

fn write_json_string(value: &str, out: &mut String) {
    out.push_str(&serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string()));
}

fn write_jsonb(value: &JsonbValue, out: &mut String) {
    match value {
        JsonbValue::Null => out.push_str("null"),
        JsonbValue::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        JsonbValue::Number(number) => out.push_str(&number.to_string()),
        JsonbValue::String(text) => write_json_string(text, out),
        JsonbValue::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                write_jsonb(item, out);
            }
            out.push(']');
        }
        JsonbValue::Object(entries) => {
            let mut sorted: Vec<&(String, JsonbValue)> = entries.iter().collect();
            sorted.sort_by(|left, right| {
                left.0
                    .len()
                    .cmp(&right.0.len())
                    .then_with(|| left.0.as_bytes().cmp(right.0.as_bytes()))
            });
            out.push('{');
            for (index, (key, item)) in sorted.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                write_json_string(key, out);
                out.push_str(": ");
                write_jsonb(item, out);
            }
            out.push('}');
        }
    }
}

fn jsonb_text(value: &JsonbValue) -> String {
    let mut out = String::new();
    write_jsonb(value, &mut out);
    out
}

fn link_object(href: Option<String>, title: Option<String>) -> JsonbValue {
    let mut entries = vec![(
        "href".to_string(),
        match href {
            Some(href) => JsonbValue::String(href),
            None => JsonbValue::Null,
        },
    )];
    if let Some(title) = title {
        entries.push(("title".to_string(), JsonbValue::String(title)));
    }
    JsonbValue::Object(entries)
}

fn templated_link_object(href: String) -> JsonbValue {
    JsonbValue::Object(vec![
        ("href".to_string(), JsonbValue::String(href)),
        ("templated".to_string(), JsonbValue::Bool(true)),
    ])
}

fn optional_string(value: &Option<String>) -> JsonbValue {
    match value {
        Some(value) => JsonbValue::String(value.clone()),
        None => JsonbValue::Null,
    }
}

fn collection_base_path(view: &WorkPackageCollectionView, api_root: &str) -> String {
    match view.project_id {
        Some(project_id) => format!("{api_root}/workspaces/{project_id}/work_packages"),
        None => format!("{api_root}/work_packages"),
    }
}

#[allow(clippy::too_many_arguments)]
fn collection_href(
    view: &WorkPackageCollectionView,
    api_root: &str,
    base: &str,
    select: &str,
    offset: &str,
    page_size: &str,
) -> String {
    let links_highlighted = if view
        .highlighting_mode_param
        .as_deref()
        .is_none_or(|mode| mode == "inline")
    {
        view.highlighted_attributes_param.as_deref()
    } else {
        None
    };
    format!(
        "{base}?{}",
        build_work_package_collection_params_with_select(
            api_root,
            view.columns_param.as_deref(),
            links_highlighted,
            &view.filters_param,
            view.highlighting_mode_param.as_deref(),
            view.group_by_param.as_deref(),
            view.sort_param.as_deref(),
            view.include_subprojects,
            offset,
            page_size,
            Some(select),
            view.show_hierarchies,
            view.show_sums,
            view.timestamps_param.as_deref(),
        )
    )
}

fn user_link(user_id: Option<i64>, view: Option<&UserView>, api_root: &str) -> JsonbValue {
    match (user_id, view) {
        (Some(user_id), Some(view)) => link_object(
            Some(format!("{api_root}/users/{user_id}")),
            Some(view.name.clone()),
        ),
        _ => link_object(None, None),
    }
}

fn build_element_json(
    view: &WorkPackageView,
    api_root: &str,
    keys: &[&str],
    select_all: bool,
    any_link_selected: bool,
) -> JsonbValue {
    let selected = |name: &str| select_all || keys.contains(&name);
    let mut entries: Vec<(String, JsonbValue)> = Vec::new();
    if selected("_type") {
        entries.push((
            "_type".to_string(),
            JsonbValue::String("WorkPackage".to_string()),
        ));
    }
    if selected("id") {
        entries.push(("id".to_string(), JsonbValue::Number(view.record.id)));
    }
    if selected("displayId") {
        entries.push((
            "displayId".to_string(),
            JsonbValue::String(view.record.id.to_string()),
        ));
    }
    if selected("subject") {
        entries.push((
            "subject".to_string(),
            JsonbValue::String(view.record.subject.clone()),
        ));
    }
    if view.is_milestone {
        if selected("date") {
            entries.push(("date".to_string(), optional_string(&view.record.start_date)));
        }
    } else {
        if selected("startDate") {
            entries.push((
                "startDate".to_string(),
                optional_string(&view.record.start_date),
            ));
        }
        if selected("dueDate") {
            entries.push((
                "dueDate".to_string(),
                optional_string(&view.record.due_date),
            ));
        }
    }
    if any_link_selected {
        let mut links: Vec<(String, JsonbValue)> = Vec::new();
        if selected("self") {
            links.push((
                "self".to_string(),
                link_object(
                    Some(format!("{api_root}/work_packages/{}", view.record.id)),
                    Some(view.record.subject.clone()),
                ),
            ));
        }
        if selected("project") {
            links.push((
                "project".to_string(),
                link_object(
                    Some(format!("{api_root}/projects/{}", view.record.project_id)),
                    Some(view.project_view.name.clone().unwrap_or_default()),
                ),
            ));
        }
        if selected("status") {
            links.push((
                "status".to_string(),
                link_object(
                    Some(format!("{api_root}/statuses/{}", view.record.status_id)),
                    Some(view.status_view.name.clone()),
                ),
            ));
        }
        if selected("type") {
            links.push((
                "type".to_string(),
                link_object(
                    Some(format!("{api_root}/types/{}", view.record.type_id)),
                    Some(view.type_view.name.clone()),
                ),
            ));
        }
        if selected("author") {
            links.push((
                "author".to_string(),
                link_object(
                    Some(format!("{api_root}/users/{}", view.record.author_id)),
                    Some(view.author_view.name.clone()),
                ),
            ));
        }
        if selected("assignee") {
            links.push((
                "assignee".to_string(),
                user_link(
                    view.record.assigned_to_id,
                    view.assignee_view.as_ref(),
                    api_root,
                ),
            ));
        }
        if selected("responsible") {
            links.push((
                "responsible".to_string(),
                user_link(
                    view.record.responsible_id,
                    view.responsible_view.as_ref(),
                    api_root,
                ),
            ));
        }
        entries.push(("_links".to_string(), JsonbValue::Object(links)));
    }
    JsonbValue::Object(entries)
}

#[allow(clippy::too_many_arguments)]
fn simple_collection_root_entries(
    total: i64,
    count: i64,
    page: i64,
    page_size: i64,
    filters_json: &str,
    sort_json: Option<&str>,
    root: &SelectNode,
    root_keys: &[&str],
    base_path: &str,
) -> Vec<(String, JsonbValue)> {
    let root_all = root_keys.contains(&"*");
    let root_has = |name: &str| root_all || root_keys.contains(&name);
    let mut entries: Vec<(String, JsonbValue)> = Vec::new();
    if root_has("_type") {
        entries.push((
            "_type".to_string(),
            JsonbValue::String("Collection".to_string()),
        ));
    }
    if root_has("count") {
        entries.push(("count".to_string(), JsonbValue::Number(count)));
    }
    if root_has("total") {
        entries.push(("total".to_string(), JsonbValue::Number(total)));
    }
    if root_has("pageSize") {
        entries.push(("pageSize".to_string(), JsonbValue::Number(page_size)));
    }
    if root_has("offset") {
        entries.push(("offset".to_string(), JsonbValue::Number(page)));
    }
    let link_names = [
        "self",
        "jumpTo",
        "changeSize",
        "previousByOffset",
        "nextByOffset",
    ];
    let any_link_selected = root_all || root_keys.iter().any(|key| link_names.contains(key));
    if any_link_selected {
        let select_href = normalized_select_href(root);
        let page_str = page.to_string();
        let page_size_str = page_size.to_string();
        let make = |offset: &str, size: &str| {
            project_collection_href(
                base_path,
                filters_json,
                offset,
                size,
                &select_href,
                sort_json,
            )
        };
        let mut links: Vec<(String, JsonbValue)> = Vec::new();
        if root_has("self") {
            links.push((
                "self".to_string(),
                link_object(Some(make(&page_str, &page_size_str)), None),
            ));
        }
        if root_has("jumpTo") {
            links.push((
                "jumpTo".to_string(),
                templated_link_object(make("{offset}", &page_size_str)),
            ));
        }
        if root_has("changeSize") {
            links.push((
                "changeSize".to_string(),
                templated_link_object(make(&page_str, "{size}")),
            ));
        }
        if root_has("previousByOffset") && page > 1 {
            links.push((
                "previousByOffset".to_string(),
                link_object(Some(make(&(page - 1).to_string(), &page_size_str)), None),
            ));
        }
        if root_has("nextByOffset") && (page as i128 * page_size as i128) < total as i128 {
            links.push((
                "nextByOffset".to_string(),
                link_object(Some(make(&(page + 1).to_string(), &page_size_str)), None),
            ));
        }
        entries.push(("_links".to_string(), JsonbValue::Object(links)));
    }
    entries
}

fn user_element_json(
    view: &UserView,
    api_root: &str,
    keys: &[&str],
    select_all: bool,
    any_link_selected: bool,
) -> JsonbValue {
    let selected = |name: &str| select_all || keys.contains(&name);
    let mut entries: Vec<(String, JsonbValue)> = Vec::new();
    if selected("_type") {
        entries.push(("_type".to_string(), JsonbValue::String("User".to_string())));
    }
    if selected("id") {
        entries.push(("id".to_string(), JsonbValue::Number(view.id)));
    }
    if selected("name") {
        entries.push(("name".to_string(), JsonbValue::String(view.name.clone())));
    }
    if selected("email") {
        if let Some(email) = view.email.as_ref() {
            entries.push(("email".to_string(), JsonbValue::String(email.clone())));
        }
    }
    if selected("firstname") {
        if let Some(firstname) = view.first_name.as_ref() {
            entries.push((
                "firstname".to_string(),
                JsonbValue::String(firstname.clone()),
            ));
        }
    }
    if selected("lastname") {
        if let Some(lastname) = view.last_name.as_ref() {
            entries.push(("lastname".to_string(), JsonbValue::String(lastname.clone())));
        }
    }
    if any_link_selected {
        let mut links: Vec<(String, JsonbValue)> = Vec::new();
        if selected("self") {
            links.push((
                "self".to_string(),
                link_object(
                    Some(format!("{api_root}/users/{}", view.id)),
                    Some(view.name.clone()),
                ),
            ));
        }
        entries.push(("_links".to_string(), JsonbValue::Object(links)));
    }
    JsonbValue::Object(entries)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn user_collection_select_json(
    elements: &[UserView],
    total: i64,
    page: i64,
    page_size: i64,
    filters_json: &str,
    sort_json: Option<&str>,
    raw_select: &str,
    base_path: &str,
    api_root: &str,
    principal_mode: bool,
) -> Result<String, ApiError> {
    let root = parse_select_tree(raw_select);
    let valid_elements: &[&str] = if principal_mode {
        &PRINCIPAL_ELEMENT_VALID_SELECTS
    } else {
        &USER_ELEMENT_VALID_SELECTS
    };
    let elements_node = root
        .children
        .iter()
        .find(|(key, _)| key == "elements")
        .map(|(_, node)| node);
    let elements_selection = elements_node.filter(|node| !node.children.is_empty());
    if let Some(node) = elements_selection {
        let keys = cleaned_select_keys(node);
        ensure_valid_selects(&keys, valid_elements)?;
    }
    let root_keys = cleaned_select_keys(&root);
    ensure_valid_selects(&root_keys, &ROOT_VALID_SELECTS)?;
    let root_all = root_keys.contains(&"*");
    if elements.is_empty()
        && !(root_all
            || root_keys.contains(&"count")
            || only_total_selected(&root)
            || elements_selection.is_some())
    {
        return Err(ApiError::internal());
    }
    let mut entries = simple_collection_root_entries(
        total,
        elements.len() as i64,
        page,
        page_size,
        filters_json,
        sort_json,
        &root,
        &root_keys,
        base_path,
    );
    if let Some(node) = elements_selection {
        let keys = cleaned_select_keys(node);
        let select_all = keys.contains(&"*");
        let any_link_selected = select_all || keys.contains(&"self");
        let rendered: Vec<JsonbValue> = elements
            .iter()
            .map(|element| {
                user_element_json(element, api_root, &keys, select_all, any_link_selected)
            })
            .collect();
        entries.push((
            "_embedded".to_string(),
            JsonbValue::Object(vec![("elements".to_string(), JsonbValue::Array(rendered))]),
        ));
    }
    Ok(jsonb_text(&JsonbValue::Object(entries)))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn named_principal_collection_select_json(
    elements: &[(i64, String)],
    element_type: &str,
    link_segment: &str,
    total: i64,
    page: i64,
    page_size: i64,
    filters_json: &str,
    sort_json: Option<&str>,
    raw_select: &str,
    base_path: &str,
    api_root: &str,
) -> Result<String, ApiError> {
    let root = parse_select_tree(raw_select);
    let elements_node = root
        .children
        .iter()
        .find(|(key, _)| key == "elements")
        .map(|(_, node)| node);
    let elements_selection = elements_node.filter(|node| !node.children.is_empty());
    if let Some(node) = elements_selection {
        let keys = cleaned_select_keys(node);
        ensure_valid_selects(&keys, &PRINCIPAL_ELEMENT_VALID_SELECTS)?;
    }
    let root_keys = cleaned_select_keys(&root);
    ensure_valid_selects(&root_keys, &ROOT_VALID_SELECTS)?;
    let root_all = root_keys.contains(&"*");
    if elements.is_empty()
        && !(root_all
            || root_keys.contains(&"count")
            || only_total_selected(&root)
            || elements_selection.is_some())
    {
        return Err(ApiError::internal());
    }
    let mut entries = simple_collection_root_entries(
        total,
        elements.len() as i64,
        page,
        page_size,
        filters_json,
        sort_json,
        &root,
        &root_keys,
        base_path,
    );
    if let Some(node) = elements_selection {
        let keys = cleaned_select_keys(node);
        let select_all = keys.contains(&"*");
        let selected = |name: &str| select_all || keys.contains(&name);
        let any_link_selected = select_all || keys.contains(&"self");
        let rendered: Vec<JsonbValue> = elements
            .iter()
            .map(|(id, name)| {
                let mut item: Vec<(String, JsonbValue)> = Vec::new();
                if selected("_type") {
                    item.push((
                        "_type".to_string(),
                        JsonbValue::String(element_type.to_string()),
                    ));
                }
                if selected("id") {
                    item.push(("id".to_string(), JsonbValue::Number(*id)));
                }
                if selected("name") {
                    item.push(("name".to_string(), JsonbValue::String(name.clone())));
                }
                if any_link_selected {
                    let mut links: Vec<(String, JsonbValue)> = Vec::new();
                    if selected("self") {
                        links.push((
                            "self".to_string(),
                            link_object(
                                Some(format!("{api_root}/{link_segment}/{id}")),
                                Some(name.clone()),
                            ),
                        ));
                    }
                    item.push(("_links".to_string(), JsonbValue::Object(links)));
                }
                JsonbValue::Object(item)
            })
            .collect();
        entries.push((
            "_embedded".to_string(),
            JsonbValue::Object(vec![("elements".to_string(), JsonbValue::Array(rendered))]),
        ));
    }
    Ok(jsonb_text(&JsonbValue::Object(entries)))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn actions_collection_select_json(
    elements: &[ActionView],
    total: i64,
    page: i64,
    page_size: i64,
    filters_json: &str,
    raw_select: &str,
    base_path: &str,
    api_root: &str,
) -> Result<String, ApiError> {
    let root = parse_select_tree(raw_select);
    let elements_node = root
        .children
        .iter()
        .find(|(key, _)| key == "elements")
        .map(|(_, node)| node);
    let elements_selection = elements_node.filter(|node| !node.children.is_empty());
    if let Some(node) = elements_selection {
        let keys = cleaned_select_keys(node);
        ensure_valid_selects(&keys, &ACTION_ELEMENT_VALID_SELECTS)?;
    }
    let root_keys = cleaned_select_keys(&root);
    ensure_valid_selects(&root_keys, &ROOT_VALID_SELECTS)?;
    let root_all = root_keys.contains(&"*");
    if elements.is_empty()
        && !(root_all
            || root_keys.contains(&"count")
            || only_total_selected(&root)
            || elements_selection.is_some())
    {
        return Err(ApiError::internal());
    }
    let mut entries = simple_collection_root_entries(
        total,
        elements.len() as i64,
        page,
        page_size,
        filters_json,
        None,
        &root,
        &root_keys,
        base_path,
    );
    if let Some(node) = elements_selection {
        let keys = cleaned_select_keys(node);
        let select_all = keys.contains(&"*");
        let selected = |name: &str| select_all || keys.contains(&name);
        let any_link_selected = select_all || keys.contains(&"self");
        let rendered: Vec<JsonbValue> = elements
            .iter()
            .map(|element| {
                let mut item: Vec<(String, JsonbValue)> = Vec::new();
                if selected("_type") {
                    item.push((
                        "_type".to_string(),
                        JsonbValue::String("Action".to_string()),
                    ));
                }
                if selected("id") {
                    item.push(("id".to_string(), JsonbValue::String(element.id.clone())));
                }
                if any_link_selected {
                    let mut links: Vec<(String, JsonbValue)> = Vec::new();
                    if selected("self") {
                        links.push((
                            "self".to_string(),
                            link_object(Some(format!("{api_root}/actions/{}", element.id)), None),
                        ));
                    }
                    item.push(("_links".to_string(), JsonbValue::Object(links)));
                }
                JsonbValue::Object(item)
            })
            .collect();
        entries.push((
            "_embedded".to_string(),
            JsonbValue::Object(vec![("elements".to_string(), JsonbValue::Array(rendered))]),
        ));
    }
    Ok(jsonb_text(&JsonbValue::Object(entries)))
}

pub(crate) fn notification_collection_select_json(
    page: i64,
    page_size: i64,
    filters_json: &str,
    sort_json: Option<&str>,
    raw_select: &str,
    base_path: &str,
) -> Result<String, ApiError> {
    let root = parse_select_tree(raw_select);
    if root.children.iter().any(|(key, _)| key == "elements") {
        return Err(ApiError::internal());
    }
    let root_keys = cleaned_select_keys(&root);
    ensure_valid_selects(&root_keys, &ROOT_VALID_SELECTS)?;
    let root_all = root_keys.contains(&"*");
    if !(root_all || root_keys.contains(&"count") || only_total_selected(&root)) {
        return Err(ApiError::internal());
    }
    let entries = simple_collection_root_entries(
        0,
        0,
        page,
        page_size,
        filters_json,
        sort_json,
        &root,
        &root_keys,
        base_path,
    );
    Ok(jsonb_text(&JsonbValue::Object(entries)))
}

fn project_collection_href(
    base_path: &str,
    filters_json: &str,
    offset: &str,
    page_size: &str,
    select: &str,
    sort_json: Option<&str>,
) -> String {
    let mut query = format!(
        "filters={}&offset={}&pageSize={}&select={}",
        encode_query_component(filters_json),
        encode_query_component(offset),
        encode_query_component(page_size),
        encode_query_component(select)
    );
    if let Some(sort_json) = sort_json {
        query.push_str("&sortBy=");
        query.push_str(&encode_query_component(sort_json));
    }
    format!("{base_path}?{query}")
}

fn project_element_json(
    view: &ProjectDetailView,
    api_root: &str,
    element_type: &str,
    keys: &[&str],
    select_all: bool,
    any_link_selected: bool,
) -> JsonbValue {
    let selected = |name: &str| select_all || keys.contains(&name);
    let mut entries: Vec<(String, JsonbValue)> = Vec::new();
    if selected("_type") {
        entries.push((
            "_type".to_string(),
            JsonbValue::String(element_type.to_string()),
        ));
    }
    if selected("id") {
        entries.push(("id".to_string(), JsonbValue::Number(view.id)));
    }
    if selected("name") {
        entries.push(("name".to_string(), optional_string(&view.name)));
    }
    if selected("identifier") {
        entries.push(("identifier".to_string(), optional_string(&view.identifier)));
    }
    if selected("active") {
        entries.push(("active".to_string(), JsonbValue::Bool(view.active)));
    }
    if selected("public") {
        entries.push(("public".to_string(), JsonbValue::Bool(view.public)));
    }
    if any_link_selected {
        let mut links: Vec<(String, JsonbValue)> = Vec::new();
        if selected("self") {
            links.push((
                "self".to_string(),
                link_object(
                    Some(format!("{api_root}/projects/{}", view.id)),
                    view.name.clone(),
                ),
            ));
        }
        if selected("ancestors") {
            links.push(("ancestors".to_string(), JsonbValue::Array(Vec::new())));
        }
        entries.push(("_links".to_string(), JsonbValue::Object(links)));
    }
    JsonbValue::Object(entries)
}

pub(crate) fn project_collection_select_json(
    view: &ProjectListView,
    raw_select: &str,
    base_path: &str,
    element_type: &str,
    api_root: &str,
) -> Result<String, ApiError> {
    let root = parse_select_tree(raw_select);
    let elements_node = root
        .children
        .iter()
        .find(|(key, _)| key == "elements")
        .map(|(_, node)| node);
    let elements_selection = elements_node.filter(|node| !node.children.is_empty());
    if let Some(node) = elements_selection {
        let keys = cleaned_select_keys(node);
        ensure_valid_selects(&keys, &PROJECT_ELEMENT_VALID_SELECTS)?;
    }
    let root_keys = cleaned_select_keys(&root);
    ensure_valid_selects(&root_keys, &ROOT_VALID_SELECTS)?;

    let root_all = root_keys.contains(&"*");
    let root_has = |name: &str| root_all || root_keys.contains(&name);
    if view.elements.is_empty()
        && !(root_has("count") || only_total_selected(&root) || elements_selection.is_some())
    {
        return Err(ApiError::internal());
    }
    let mut entries: Vec<(String, JsonbValue)> = Vec::new();
    if root_has("_type") {
        entries.push((
            "_type".to_string(),
            JsonbValue::String("Collection".to_string()),
        ));
    }
    if root_has("count") {
        entries.push((
            "count".to_string(),
            JsonbValue::Number(view.elements.len() as i64),
        ));
    }
    if root_has("total") {
        entries.push(("total".to_string(), JsonbValue::Number(view.total)));
    }
    if root_has("pageSize") {
        entries.push(("pageSize".to_string(), JsonbValue::Number(view.page_size)));
    }
    if root_has("offset") {
        entries.push(("offset".to_string(), JsonbValue::Number(view.page)));
    }
    let link_names = [
        "self",
        "jumpTo",
        "changeSize",
        "previousByOffset",
        "nextByOffset",
    ];
    let any_link_selected = root_all || root_keys.iter().any(|key| link_names.contains(key));
    if any_link_selected {
        let select_href = normalized_select_href(&root);
        let page_str = view.page.to_string();
        let page_size_str = view.page_size.to_string();
        let make = |offset: &str, size: &str| {
            project_collection_href(
                base_path,
                &view.filters_json,
                offset,
                size,
                &select_href,
                view.sort_json.as_deref(),
            )
        };
        let mut links: Vec<(String, JsonbValue)> = Vec::new();
        if root_has("self") {
            links.push((
                "self".to_string(),
                link_object(Some(make(&page_str, &page_size_str)), None),
            ));
        }
        if root_has("jumpTo") {
            links.push((
                "jumpTo".to_string(),
                templated_link_object(make("{offset}", &page_size_str)),
            ));
        }
        if root_has("changeSize") {
            links.push((
                "changeSize".to_string(),
                templated_link_object(make(&page_str, "{size}")),
            ));
        }
        if root_has("previousByOffset") && view.page > 1 {
            links.push((
                "previousByOffset".to_string(),
                link_object(
                    Some(make(&(view.page - 1).to_string(), &page_size_str)),
                    None,
                ),
            ));
        }
        if root_has("nextByOffset")
            && (view.page as i128 * view.page_size as i128) < view.total as i128
        {
            links.push((
                "nextByOffset".to_string(),
                link_object(
                    Some(make(&(view.page + 1).to_string(), &page_size_str)),
                    None,
                ),
            ));
        }
        entries.push(("_links".to_string(), JsonbValue::Object(links)));
    }
    if let Some(node) = elements_selection {
        let keys = cleaned_select_keys(node);
        let select_all = keys.contains(&"*");
        let any_element_link =
            select_all || keys.iter().any(|key| matches!(*key, "self" | "ancestors"));
        let elements: Vec<JsonbValue> = view
            .elements
            .iter()
            .map(|element| {
                project_element_json(
                    element,
                    api_root,
                    element_type,
                    &keys,
                    select_all,
                    any_element_link,
                )
            })
            .collect();
        entries.push((
            "_embedded".to_string(),
            JsonbValue::Object(vec![("elements".to_string(), JsonbValue::Array(elements))]),
        ));
    }
    Ok(jsonb_text(&JsonbValue::Object(entries)))
}

pub(crate) fn work_package_collection_select_json(
    view: &WorkPackageCollectionView,
    raw_select: &str,
    api_root: &str,
) -> Result<String, ApiError> {
    let root = parse_select_tree(raw_select);
    let elements_node = root
        .children
        .iter()
        .find(|(key, _)| key == "elements")
        .map(|(_, node)| node);
    let elements_selection = elements_node.filter(|node| !node.children.is_empty());
    if let Some(node) = elements_selection {
        let keys = cleaned_select_keys(node);
        ensure_valid_selects(&keys, &ELEMENT_VALID_SELECTS)?;
    }
    let root_keys = cleaned_select_keys(&root);
    ensure_valid_selects(&root_keys, &ROOT_VALID_SELECTS)?;

    let root_all = root_keys.contains(&"*");
    let root_has = |name: &str| root_all || root_keys.contains(&name);
    let mut entries: Vec<(String, JsonbValue)> = Vec::new();
    if root_has("_type") {
        entries.push((
            "_type".to_string(),
            JsonbValue::String("WorkPackageCollection".to_string()),
        ));
    }
    if root_has("count") {
        entries.push((
            "count".to_string(),
            JsonbValue::Number(view.elements.len() as i64),
        ));
    }
    if root_has("total") {
        entries.push(("total".to_string(), JsonbValue::Number(view.total as i64)));
    }
    if root_has("pageSize") {
        entries.push(("pageSize".to_string(), JsonbValue::Number(view.page_size)));
    }
    if root_has("offset") {
        entries.push(("offset".to_string(), JsonbValue::Number(view.page)));
    }

    let link_names = [
        "self",
        "jumpTo",
        "changeSize",
        "previousByOffset",
        "nextByOffset",
    ];
    let any_link_selected = root_all || root_keys.iter().any(|key| link_names.contains(key));
    if any_link_selected {
        let select_href = normalized_select_href(&root);
        let base = collection_base_path(view, api_root);
        let page_str = view.page.to_string();
        let page_size_str = view.page_size.to_string();
        let mut links: Vec<(String, JsonbValue)> = Vec::new();
        if root_has("self") {
            let href = collection_href(
                view,
                api_root,
                &base,
                &select_href,
                &page_str,
                &page_size_str,
            );
            links.push(("self".to_string(), link_object(Some(href), None)));
        }
        if root_has("jumpTo") {
            let href = collection_href(
                view,
                api_root,
                &base,
                &select_href,
                "{offset}",
                &page_size_str,
            );
            links.push(("jumpTo".to_string(), templated_link_object(href)));
        }
        if root_has("changeSize") {
            let href = collection_href(view, api_root, &base, &select_href, &page_str, "{size}");
            links.push(("changeSize".to_string(), templated_link_object(href)));
        }
        if root_has("previousByOffset") && view.page > 1 {
            let previous = (view.page - 1).to_string();
            let href = collection_href(
                view,
                api_root,
                &base,
                &select_href,
                &previous,
                &page_size_str,
            );
            links.push((
                "previousByOffset".to_string(),
                link_object(Some(href), None),
            ));
        }
        if root_has("nextByOffset")
            && (view.page as i128 * view.page_size as i128) < view.total as i128
        {
            let next = (view.page + 1).to_string();
            let href = collection_href(view, api_root, &base, &select_href, &next, &page_size_str);
            links.push(("nextByOffset".to_string(), link_object(Some(href), None)));
        }
        entries.push(("_links".to_string(), JsonbValue::Object(links)));
    }

    if let Some(node) = elements_selection {
        let keys = cleaned_select_keys(node);
        let select_all = keys.contains(&"*");
        let element_link_names = [
            "self",
            "project",
            "status",
            "type",
            "author",
            "assignee",
            "responsible",
        ];
        let any_element_link =
            select_all || keys.iter().any(|key| element_link_names.contains(key));
        let elements: Vec<JsonbValue> = view
            .elements
            .iter()
            .map(|element| {
                build_element_json(element, api_root, &keys, select_all, any_element_link)
            })
            .collect();
        entries.push((
            "_embedded".to_string(),
            JsonbValue::Object(vec![("elements".to_string(), JsonbValue::Array(elements))]),
        ));
    }

    Ok(jsonb_text(&JsonbValue::Object(entries)))
}
