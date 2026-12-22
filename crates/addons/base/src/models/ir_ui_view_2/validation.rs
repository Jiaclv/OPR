//! Port of `odoo/addons/base/models/ir_ui_view.py` lines 1842-2509
//! (unit base-ir-ui-view-2): the view validation of the second part of
//! `IrUiView` â€" `_validate_view`, the per-tag validators and the validation
//! tools.
//!
//! The Python tag helpers take `name_manager` and `node_info` dicts; the
//! port passes the model recordset where Python only uses
//! `name_manager.model`, the [`NodeInfo`][super::NodeInfo] struct for the
//! dict, and `todo!`s every statement that touches the NameManager itself
//! (unit base-ir-ui-view-base).

use std::collections::HashSet;
use std::sync::{Arc, OnceLock};

use odoo::prelude::*;
use odoo_orm::fields::FieldType;
use odoo_orm::method;
use odoo_orm::prelude::*;
use regex::Regex;
use odoo_tools::safe_eval::ast::Expr;
use odoo_tools::view_validation::{get_dict_asts, get_domain_value_names, get_expression_field_names};
use odoo_tools::xml_utils::tree::XmlNode;

use super::{
    att_names, comp_re, field_description_searchable, log_view_warning, nm_node_info, nm_of,
    node_ref, view_error, NodeInfo, QUARTER_PERIODS, RELATIVE_PERIODS, VIEW_MODIFIERS,
};

/// `re.fullmatch(r"(year|month)((-|\+)[1-9]\d*)?", default_period)`
/// (ir_ui_view.py:2073).
fn default_period_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(?:year|month)(?:[-+][1-9]\d*)?$").unwrap())
}

/// `re.match(r'^(t\-att\-|t\-attf\-)?data-tooltip(-template|-info)$', attr)`
/// (ir_ui_view.py:2315).
fn tooltip_attr_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(?:t-att-|t-attf-)?data-tooltip(?:-template|-info)$").unwrap())
}

/// Python truthiness of an attribute value (`None` and `""` are falsy).
fn truthy(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.is_empty())
}

// ---------------------------------------------------------------------------
// view validation (ir_ui_view.py:1842-1921)
// ---------------------------------------------------------------------------

/// `_validate_view(node, model_name, view_type=None, editable=True,
/// node_info=None)` (ir_ui_view.py:1846): validate the given architecture
/// node and return its corresponding NameManager.
pub async fn _validate_view<'d>(
    recs: &Records,
    node: XmlNode<'d>,
    model_name: &str,
    view_type: Option<&str>,
    editable: bool,
    node_info: Option<&NodeInfo<'d>>,
) -> OdooResult<crate::models::ir_ui_view_base::NameManager> {
    use crate::models::ir_ui_view_base::NameManager;

    recs.ensure_one()?;

    // view_type = view_type or self.type
    let declared_view_type = match view_type.filter(|view_type| !view_type.is_empty()) {
        Some(view_type) => view_type.to_string(),
        None => recs.get("type").await?.to_string(),
    };
    if node.tag().as_deref() != Some(declared_view_type.as_str()) {
        return Err(view_error(
            recs,
            format!(
                "The root node of a {declared_view_type} view should be a <{declared_view_type}>, \
                 not a <{tag}>",
                tag = node.tag().unwrap_or_default(),
            ),
            Some(&node),
        )
        .await
        .expect_err("_raise_view_error raises"));
    }
    if !recs.env().contains_model(model_name) {
        return Err(view_error(recs, format!("Model not found: {model_name}"), Some(&node))
            .await
            .expect_err("_raise_view_error raises"));
    }

    let group_definitions = super::group_definitions(recs).await?;

    // model_groups/view_groups: access groups for the model/view
    let mut model_groups = match node_info {
        Some(node_info) => node_info.model_groups.clone(),
        None => group_definitions.universe(),
    };
    let view_groups = match node_info {
        Some(node_info) => node_info.view_groups.clone(),
        None => group_definitions.universe(),
    };
    let parent_name_manager = node_info.and_then(|node_info| node_info.name_manager.clone());

    // combine model access groups with this model's access groups
    let access_groups = super::postprocess::_get_access_groups(recs, &group_definitions, model_name).await?;
    model_groups = model_groups.intersection(&access_groups);

    // fields_get() optimization: validation does not require translations
    let model = recs.env().model(model_name).with_context(odoo_orm::records::ContextReplace(vals! {"lang": null}));
    let name_manager = NameManager::new(&model, parent_name_manager.as_ref(), model_groups.clone()).await?;

    let view_type = node.tag().unwrap_or_default().to_string();
    // use a stack to recursively traverse the tree
    let mut stack = vec![(node, view_groups, editable, false)];
    while let Some((node, view_groups, editable, validate)) = stack.pop() {
        // compute default
        let validate = validate
            || node.get("__validate__").map(|value| !value.is_empty()).unwrap_or(false);
        let mut node_info = NodeInfo {
            editable: editable && super::postprocess::_editable_node(recs, &model, node).await?,
            validate,
            view_type: view_type.clone(),
            mobile: false,
            model_groups: model_groups.clone(),
            view_groups: view_groups.clone(),
            name_manager: Some(name_manager.clone()),
            children: None,
        };

        if let Some(groups) = node.get("groups").filter(|groups| !groups.is_empty()) {
            for group_name in groups.replace('!', "").split(',') {
                name_manager.must_exist_group(group_name, &node_ref(&node)?);
            }
            node_info.view_groups =
                node_info.view_groups.intersection(&group_definitions.parse(groups, false)?);
        }

        // tag-specific validation
        Box::pin(dispatch_validate_tag(recs, &model, node, &mut node_info)).await?;

        if validate {
            Box::pin(_validate_attributes(recs, node, &mut node_info)).await?;
        }

        for child in node.element_children().into_iter().rev() {
            stack.push((child, node_info.view_groups.clone(), node_info.editable, validate));
        }
    }

    name_manager.check(recs).await?;

    Ok(name_manager)
}

// ---------------------------------------------------------------------------
// Node validator (ir_ui_view.py:1923-2205)
// ---------------------------------------------------------------------------

/// `_validate_tag_form(node, name_manager, node_info)` (ir_ui_view.py:1926).
pub async fn _validate_tag_form<'d>(
    _recs: &Records,
    _model: &Records,
    _node: XmlNode<'d>,
    _node_info: &NodeInfo<'d>,
) -> OdooResult<()> {
    Ok(())
}

/// `_validate_tag_list(node, name_manager, node_info)` (ir_ui_view.py:1929).
pub async fn _validate_tag_list<'d>(
    recs: &Records,
    model: &Records,
    node: XmlNode<'d>,
    node_info: &NodeInfo<'d>,
) -> OdooResult<()> {
    // reuse form view validation
    _validate_tag_form(recs, model, node, node_info).await?;
    if !node_info.validate {
        return Ok(());
    }
    // inline list views inside form views aren't rng validated, so we must
    // validate the editable attribute in python
    if let Some(editable_attr) = truthy(node.get("editable")) {
        if editable_attr != "top" && editable_attr != "bottom" {
            // 'The "editable" attribute of list views must be "top" or "bottom", received %(value)s'
            return view_error(
                recs,
                format!(
                    "The \"editable\" attribute of list views must be \"top\" or \"bottom\", \
                     received {editable_attr}"
                ),
                Some(&node),
            )
            .await;
        }
    }
    let allowed_tags = ["field", "button", "control", "groupby", "widget", "header", "column"];
    for child in node.element_children().into_iter().filter(|child| child.is_element()) {
        let tag = child.tag().unwrap_or_default();
        if !allowed_tags.contains(&tag.as_str()) {
            // 'List child can only have one of %(tags)s tag (not %(wrong_tag)s)'
            return view_error(
                recs,
                format!(
                    "List child can only have one of {} tag (not {tag})",
                    allowed_tags.join(", "),
                ),
                Some(&node),
            )
            .await;
        }
    }
    Ok(())
}

/// `_validate_tag_graph(node, name_manager, node_info)` (ir_ui_view.py:1952).
pub async fn _validate_tag_graph<'d>(
    recs: &Records,
    _model: &Records,
    node: XmlNode<'d>,
    node_info: &NodeInfo<'d>,
) -> OdooResult<()> {
    if !node_info.validate {
        return Ok(());
    }
    for child in node.element_children().into_iter().filter(|child| child.is_element()) {
        if child.tag().as_deref() != Some("field") {
            return view_error(
                recs,
                format!(
                    "A <graph> can only contains <field> nodes, found a <{}>",
                    child.tag().unwrap_or_default(),
                ),
                Some(&node),
            )
            .await;
        }
    }
    Ok(())
}

/// `_validate_tag_calendar(node, name_manager, node_info)` (ir_ui_view.py:1960).
pub async fn _validate_tag_calendar<'d>(
    _recs: &Records,
    _model: &Records,
    node: XmlNode<'d>,
    node_info: &NodeInfo<'d>,
) -> OdooResult<()> {
    let name_manager = nm_of(node_info)?;
    let nm_info = nm_node_info(node_info);
    let snapshot = node_ref(&node)?;
    for additional_field in ["date_start", "date_stop", "color", "all_day"] {
        if let Some(fnames) = truthy(node.get(additional_field)) {
            // fnames.split('.', 1)[0]
            let name = fnames.split_once('.').map_or(fnames, |(head, _)| head);
            name_manager.has_field(&snapshot, name, &nm_info, None);
        }
    }
    for f in node.element_children() {
        if f.tag().as_deref() == Some("filter") {
            name_manager.has_field(&snapshot, f.get("name").unwrap_or_default(), &nm_info, None);
        }
    }
    Ok(())
}

/// `_validate_tag_search(node, name_manager, node_info)` (ir_ui_view.py:1968).
pub async fn _validate_tag_search<'d>(
    recs: &Records,
    model: &Records,
    node: XmlNode<'d>,
    node_info: &NodeInfo<'d>,
) -> OdooResult<()> {
    // Python: `if node_info['validate'] and not node.iterdescendants(tag="field")` â€"
    // `iterdescendants` returns an iterator, which is always truthy, so the
    // `Search tag requires at least one field element` warning never fires in
    // Python; kept for fidelity by not logging it.
    let _ = (recs, node_info);

    let searchpanels: Vec<XmlNode<'d>> = node
        .element_children()
        .into_iter()
        .filter(|child| child.tag().as_deref() == Some("searchpanel"))
        .collect();
    if !searchpanels.is_empty() {
        if searchpanels.len() > 1 {
            return view_error(
                recs,
                "Search tag can only contain one search panel".to_string(),
                Some(&node),
            )
            .await;
        }
        node.remove(&searchpanels[0]);
        Box::pin(_validate_view(
            recs,
            searchpanels[0],
            model.model_name(),
            Some("searchpanel"),
            false,
            Some(node_info),
        ))
        .await?;
    }
    Ok(())
}

/// `_validate_tag_field(node, name_manager, node_info)` (ir_ui_view.py:1983).
pub async fn _validate_tag_field<'d>(
    recs: &Records,
    model: &Records,
    node: XmlNode<'d>,
    node_info: &mut NodeInfo<'d>,
) -> OdooResult<()> {
    let validate = node_info.validate;
    let name_manager = nm_of(node_info)?;

    let Some(name) = truthy(node.get("name")) else {
        return view_error(
            recs,
            "Field tag must have a \"name\" attribute defined".to_string(),
            Some(&node),
        )
        .await;
    };

    let field = model.class().field(name);
    if let Some(field) = field {
        if let Some(groups) = super::field_groups_xmlids(field).filter(|groups| !groups.is_empty()) {
            // node_info['model_groups'] &= group_definitions.parse(field.groups, ...)
            let definitions = super::group_definitions(recs).await?;
            node_info.model_groups =
                node_info.model_groups.intersection(&definitions.parse(groups, false)?);
        }

        if validate && field.ty.is_relational() {
            // domain = node.get('domain') or node_info['editable'] and
            //          field._description_domain(self.env)
            let domain: Option<Value> = match truthy(node.get("domain")) {
                Some(domain) => Some(v!(domain)),
                None => {
                    if node_info.editable {
                        Some(odoo_orm::fields_relational::description_domain(field, recs.env()).await?)
                    } else {
                        None
                    }
                }
            };
            if let Some(domain) = domain.and_then(|domain| domain.as_str().map(str::to_string)) {
                // dynamic domain: in [('foo', '=', bar)], field 'foo' must
                // exist on the comodel and field 'bar' must be in the view
                let desc = if truthy(node.get("domain")).is_some() {
                    format!("domain of <field name=\"{name}\">")
                } else {
                    // Python: f"domain of python field {name!r}"
                    format!("domain of python field '{name}'")
                };
                Box::pin(_validate_domain_identifiers(
                    recs,
                    node,
                    &domain,
                    &desc,
                    field.comodel().unwrap_or_default(),
                    node_info,
                ))
                .await?;
            }
        } else if validate && truthy(node.get("domain")).is_some() {
            let domain = node.get("domain").unwrap_or_default();
            // 'Domain on non-relational field "%(name)s" makes no sense (domain:%(domain)s)'
            return view_error(
                recs,
                format!("Domain on non-relational field \"{name}\" makes no sense (domain:{domain})"),
                Some(&node),
            )
            .await;
        }

        if field.ty == FieldType::Properties
            && odoo_orm::fields_properties::definition_record(field).is_some()
            && node_info.view_type != "search"
        {
            // must_have_fields(node, [definition_record], node_info,
            //                  use=f"definition record of {field.name}")
            // (`_description_definition_record` is `definition_record`)
            let definition_record =
                odoo_orm::fields_properties::definition_record(field).unwrap_or_default().to_string();
            let snapshot = node_ref(&node)?;
            name_manager.must_have_fields(
                &snapshot,
                &[definition_record],
                &nm_node_info(node_info),
                v!(format!("definition record of {}", field.name)),
            )?;
        }

        for child in node.element_children() {
            if !matches!(
                child.tag().as_deref(),
                Some("form" | "list" | "graph" | "kanban" | "calendar")
            ) {
                continue;
            }
            node.remove(&child);
            Box::pin(_validate_view(
                recs,
                child,
                field.comodel().unwrap_or_default(),
                child.tag().as_deref(),
                node_info.editable,
                Some(node_info),
            ))
            .await?;
        }
    } else if validate {
        // elif validate and name not in name_manager.field_info: raise
        let field_info = name_manager.field_info().await?;
        if !field_info.contains_key(name) {
            return view_error(
                recs,
                format!("Field \"{name}\" does not exist in model \"{}\"", model.model_name()),
                Some(&node),
            )
            .await;
        }
    }

    // name_manager.has_field(node, name, node_info, {'id': ..., 'select': ...})
    let attrs = vals! {
        "id": node.get("id").map(Value::from).unwrap_or(null),
        "select": node.get("select").map(Value::from).unwrap_or(null),
    };
    let snapshot = node_ref(&node)?;
    name_manager.has_field(&snapshot, name, &nm_node_info(node_info), Some(&attrs));
    Ok(())
}

/// `_validate_tag_filter(node, name_manager, node_info)` (ir_ui_view.py:2036).
pub async fn _validate_tag_filter<'d>(
    recs: &Records,
    model: &Records,
    node: XmlNode<'d>,
    node_info: &NodeInfo<'d>,
) -> OdooResult<()> {
    if !node_info.validate {
        return Ok(());
    }
    if let Some(domain) = truthy(node.get("domain")) {
        let use_ = match truthy(node.get("name")) {
            Some(name) => format!("domain of <filter name=\"{name}\">"),
            None => "domain of <filter>".to_string(),
        };
        Box::pin(_validate_domain_identifiers(
            recs,
            node,
            domain,
            &use_,
            model.model_name(),
            node_info,
        ))
        .await?;
    }
    if truthy(node.get("end_date")).is_some() && truthy(node.get("date")).is_none() {
        return view_error(
            recs,
            "Attribute \"end_date\" requires a \"date\" attribute".to_string(),
            Some(&node),
        )
        .await;
    }
    for attribute in ["date", "end_date"] {
        let Some(field_name) = truthy(node.get(attribute)) else { continue };
        let field = model.class().field(field_name);
        if let Some(field) = field {
            if !matches!(field.ty, FieldType::Date | FieldType::Datetime) {
                // 'Field "%(field_name)s" in attribute "%(attribute)s" must be a date or datetime field'
                return view_error(
                    recs,
                    format!(
                        "Field \"{field_name}\" in attribute \"{attribute}\" must be a date or \
                         datetime field"
                    ),
                    Some(&node),
                )
                .await;
            }
            if !field_description_searchable(field) {
                // 'Unsearchable field "%(field_name)s" in attribute "%(attribute)s"'
                return view_error(
                    recs,
                    format!("Unsearchable field \"{field_name}\" in attribute \"{attribute}\""),
                    Some(&node),
                )
                .await;
            }
        } else {
            // 'Field "%(field_name)s" does not exist in model "%(model_name)s"'
            return view_error(
                recs,
                format!(
                    "Field \"{field_name}\" does not exist in model \"{}\"",
                    model.model_name(),
                ),
                Some(&node),
            )
            .await;
        }
    }
    if let Some(default_periods) =
        truthy(node.get("default_period")).filter(|_| truthy(node.get("date")).is_some())
    {
        let mut custom_options: HashSet<String> = HashSet::new();
        for child in node.element_children() {
            let name = child
                .get("name")
                .ok_or_else(|| OdooError::internal("KeyError: 'name'"))?;
            custom_options.insert(format!("custom_{name}"));
        }
        for default_period in default_periods.split(',') {
            if !default_period_re().is_match(default_period)
                && !custom_options.contains(default_period)
                && !QUARTER_PERIODS.contains(&default_period)
                && !RELATIVE_PERIODS.contains(&default_period)
            {
                // "Invalid default period %(default_period)s for date filter"
                return view_error(
                    recs,
                    format!("Invalid default period {default_period} for date filter"),
                    Some(&node),
                )
                .await;
            }
        }
    }
    Ok(())
}

/// `_validate_tag_button(node, name_manager, node_info)` (ir_ui_view.py:2081).
pub async fn _validate_tag_button<'d>(
    recs: &Records,
    model: &Records,
    node: XmlNode<'d>,
    node_info: &NodeInfo<'d>,
) -> OdooResult<()> {
    if !node_info.validate {
        // Python returns early before any check (`if not node_info['validate']`)
        return Ok(());
    }
    let name = truthy(node.get("name"));
    let special = truthy(node.get("special"));
    let type_ = truthy(node.get("type"));
    if let Some(special) = special {
        if !["cancel", "save", "add"].contains(&special) {
            // _("Invalid special '%(value)s' in button", value=special)
            return view_error(recs, format!("Invalid special '{special}' in button"), Some(&node))
                .await;
        }
    } else if let Some(type_) = type_ {
        if type_ != "action" && type_ != "object" {
            return Ok(());
        } else if name.is_none() {
            return Ok(());
        } else if type_ == "object" {
            let name = name.unwrap_or_default();
            // func = getattr(name_manager.model, name, None) -- the port finds
            // registered methods, and fields like getattr does.
            let exists = model.class().method_chain(name).is_some()
                || model.class().field(name).is_some();
            if !exists {
                // "%(action_name)s is not a valid action on %(model_name)s"
                return view_error(
                    recs,
                    format!("{name} is not a valid action on {}", model.model_name()),
                    Some(&node),
                )
                .await;
            }
            // get_public_method(name_manager.model, name) is too slow for this
            // validation, a more naive check is acceptable.
            let is_private = model
                .class()
                .method_chain(name)
                .and_then(|chain| chain.get(0))
                .map(|method| method.flags.private_)
                .unwrap_or(false);
            if name.starts_with('_') || is_private {
                // "%(method)s on %(model)s is private and cannot be called from a button"
                return view_error(
                    recs,
                    format!(
                        "{name} on {} is private and cannot be called from a button",
                        model.model_name(),
                    ),
                    Some(&node),
                )
                .await;
            }
            // try: inspect.signature(func).bind() except TypeError: warn -- the
            // port's methods carry no signature (the parameter-count warning
            // has no equivalent); Python then runs has_action unconditionally.
            let name_manager = nm_of(node_info)?;
            name_manager.has_action(name);
        } else {
            // type_ == "action": must_exist_action(name, node), then has_action
            let name_manager = nm_of(node_info)?;
            name_manager.must_exist_action(
                name.unwrap_or_default(),
                &node_ref(&node)?,
            );
            name_manager.has_action(name.unwrap_or_default());
        }
    }

    if truthy(node.get("icon")).is_some() {
        let description =
            format!("A button with icon attribute ({})", node.get("icon").unwrap_or_default());
        _validate_data_icon_accessibility(recs, node, &description).await?;
    }
    Ok(())
}

/// `_validate_tag_groupby(node, name_manager, node_info)` (ir_ui_view.py:2124):
/// groupby nodes are validated as nested views on the comodel.
pub async fn _validate_tag_groupby<'d>(
    recs: &Records,
    model: &Records,
    node: XmlNode<'d>,
    node_info: &NodeInfo<'d>,
) -> OdooResult<()> {
    let Some(name) = truthy(node.get("name")) else { return Ok(()) };
    let field = model.class().field(name);
    if let Some(field) = field {
        if node_info.validate {
            if field.ty != FieldType::Many2one {
                // "Field '%(name)s' found in 'groupby' node can only be of type many2one, found %(type)s"
                return view_error(
                    recs,
                    format!(
                        "Field '{}' found in 'groupby' node can only be of type many2one, found {}",
                        field.name,
                        field.ty.python_name(),
                    ),
                    Some(&node),
                )
                .await;
            }
            // domain = node_info['editable'] and field._description_domain(self.env)
            let domain: Option<Value> = if node_info.editable {
                Some(odoo_orm::fields_relational::description_domain(field, recs.env()).await?)
            } else {
                None
            };
            if let Some(domain) = domain.and_then(|domain| domain.as_str().map(str::to_string)) {
                let use_ = format!("domain of python field '{name}'");
                Box::pin(_validate_domain_identifiers(
                    recs,
                    node,
                    &domain,
                    &use_,
                    field.comodel().unwrap_or_default(),
                    node_info,
                ))
                .await?;
            }
        }

        // move all children nodes into a new node <groupby>
        let groupby_node = XmlNode::Element(node.document().create_element("groupby"));
        for child in node.element_children() {
            groupby_node.append(child);
        }
        // validate the node as a nested view
        Box::pin(_validate_view(
            recs,
            groupby_node,
            field.comodel().unwrap_or_default(),
            Some("groupby"),
            false,
            Some(node_info),
        ))
        .await?;
        let name_manager = nm_of(node_info)?;
        name_manager.has_field(&node_ref(&node)?, name, &nm_node_info(node_info), None);
    } else if node_info.validate {
        // "Field '%(field)s' found in 'groupby' node does not exist in model %(model)s"
        return view_error(
            recs,
            format!(
                "Field '{name}' found in 'groupby' node does not exist in model {}",
                model.model_name(),
            ),
            Some(&node),
        )
        .await;
    }
    Ok(())
}

/// `_validate_tag_searchpanel(node, name_manager, node_info)` (ir_ui_view.py:2160).
pub async fn _validate_tag_searchpanel<'d>(
    recs: &Records,
    _model: &Records,
    node: XmlNode<'d>,
    node_info: &NodeInfo<'d>,
) -> OdooResult<()> {
    if !node_info.validate {
        return Ok(());
    }
    for child in node.element_children().into_iter().filter(|child| child.is_element()) {
        if truthy(child.get("domain")).is_some() && child.get("select") != Some("multi") {
            return view_error(
                recs,
                "Searchpanel item with select multi cannot have a domain.".to_string(),
                Some(&node),
            )
            .await;
        }
    }
    Ok(())
}

/// `_validate_tag_label(node, name_manager, node_info)` (ir_ui_view.py:2168).
pub async fn _validate_tag_label<'d>(
    recs: &Records,
    _model: &Records,
    node: XmlNode<'d>,
    node_info: &NodeInfo<'d>,
) -> OdooResult<()> {
    if !node_info.validate {
        return Ok(());
    }
    // replace return not arch.xpath('//label[not(@for) and not(descendant::input)]')
    let Some(for_) = truthy(node.get("for")) else {
        // 'Label tag must contain a "for". To match label style without
        // corresponding field or button, use 'class="o_form_label"'.'
        return view_error(
            recs,
            "Label tag must contain a \"for\". To match label style without corresponding \
             field or button, use 'class=\"o_form_label\"'."
                .to_string(),
            Some(&node),
        )
        .await;
    };
    let _ = for_;
    // name_manager.must_have_name(for_, '<label for="...">')
    let name_manager = nm_of(node_info)?;
    name_manager.must_have_name(for_, "<label for=\"...\">");
    Ok(())
}

/// `_validate_tag_page(node, name_manager, node_info)` (ir_ui_view.py:2180).
pub async fn _validate_tag_page<'d>(
    recs: &Records,
    _model: &Records,
    node: XmlNode<'d>,
    node_info: &NodeInfo<'d>,
) -> OdooResult<()> {
    if !node_info.validate {
        return Ok(());
    }
    let parent = node.getparent();
    if parent.is_none() || parent.and_then(|p| p.tag()).as_deref() != Some("notebook") {
        return view_error(
            recs,
            "Page direct ancestor must be notebook".to_string(),
            Some(&node),
        )
        .await;
    }
    Ok(())
}

/// `_validate_tag_img(node, name_manager, node_info)` (ir_ui_view.py:2186).
pub async fn _validate_tag_img<'d>(
    recs: &Records,
    _model: &Records,
    node: XmlNode<'d>,
    node_info: &NodeInfo<'d>,
) -> OdooResult<()> {
    if node_info.validate
        && !att_names("alt").iter().any(|attr| truthy(node.get(attr)).is_some())
    {
        log_view_warning(
            recs,
            "<img> tag must contain an alt attribute".to_string(),
            Some(&node),
        )
        .await?;
    }
    Ok(())
}

/// `_validate_tag_a(node, name_manager, node_info)` (ir_ui_view.py:2190).
pub async fn _validate_tag_a<'d>(
    recs: &Records,
    _model: &Records,
    node: XmlNode<'d>,
    node_info: &NodeInfo<'d>,
) -> OdooResult<()> {
    // ('calendar', 'form', 'graph', 'kanban', 'pivot', 'search', 'list', 'activity')
    if node_info.validate
        && att_names("class").iter().any(|attr| {
            node.get(attr).map(|value| value.contains("btn")).unwrap_or(false)
        })
    {
        if node.get("role") != Some("button") {
            log_view_warning(
                recs,
                "\"<a>\" tag with \"btn\" class must have \"button\" role".to_string(),
                Some(&node),
            )
            .await?;
        }
    }
    Ok(())
}

/// `_validate_tag_ul(node, name_manager, node_info)` (ir_ui_view.py:2197).
pub async fn _validate_tag_ul<'d>(
    recs: &Records,
    _model: &Records,
    node: XmlNode<'d>,
    node_info: &NodeInfo<'d>,
) -> OdooResult<()> {
    if node_info.validate {
        // was applied to all nodes, but in practice only used on div and ul
        _check_dropdown_menu(recs, node).await?;
    }
    Ok(())
}

/// `_validate_tag_div(node, name_manager, node_info)` (ir_ui_view.py:2202).
pub async fn _validate_tag_div<'d>(
    recs: &Records,
    _model: &Records,
    node: XmlNode<'d>,
    node_info: &NodeInfo<'d>,
) -> OdooResult<()> {
    if node_info.validate {
        _check_dropdown_menu(recs, node).await?;
        _check_progress_bar(recs, node).await?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Validation tools (ir_ui_view.py:2207-2231)
// ---------------------------------------------------------------------------

/// `_check_dropdown_menu(node)` (ir_ui_view.py:2211).
pub async fn _check_dropdown_menu<'d>(recs: &Records, node: XmlNode<'d>) -> OdooResult<()> {
    // ('calendar', 'form', 'graph', 'kanban', 'pivot', 'search', 'list', 'activity')
    if att_names("class").iter().any(|attr| {
        node.get(attr).map(|value| value.contains("dropdown-menu")).unwrap_or(false)
    }) && node.get("role") != Some("menu")
    {
        log_view_warning(
            recs,
            "dropdown-menu class must have menu role".to_string(),
            Some(&node),
        )
        .await?;
    }
    Ok(())
}

/// `_check_progress_bar(node)` (ir_ui_view.py:2218).
pub async fn _check_progress_bar<'d>(recs: &Records, node: XmlNode<'d>) -> OdooResult<()> {
    if att_names("class").iter().any(|attr| {
        node.get(attr).map(|value| value.contains("o_progressbar")).unwrap_or(false)
    }) {
        if node.get("role") != Some("progressbar") {
            log_view_warning(
                recs,
                "o_progressbar class must have progressbar role".to_string(),
                Some(&node),
            )
            .await?;
        }
        if !att_names("aria-valuenow").iter().any(|attr| truthy(node.get(attr)).is_some()) {
            log_view_warning(
                recs,
                "o_progressbar class must have aria-valuenow attribute".to_string(),
                Some(&node),
            )
            .await?;
        }
        if !att_names("aria-valuemin").iter().any(|attr| truthy(node.get(attr)).is_some()) {
            log_view_warning(
                recs,
                "o_progressbar class must have aria-valuemin attribute".to_string(),
                Some(&node),
            )
            .await?;
        }
        // the trailing typo is in the Python source (`aria-valuemaxattribute`)
        if !att_names("aria-valuemax").iter().any(|attr| truthy(node.get(attr)).is_some()) {
            log_view_warning(
                recs,
                "o_progressbar class must have aria-valuemaxattribute".to_string(),
                Some(&node),
            )
            .await?;
        }
    }
    Ok(())
}

/// `_is_qweb_based_view(view_type)` (ir_ui_view.py:2233) â€" overridden by
/// mail, web_gantt, web_hierarchy and web_map; registered on the model so
/// they can specialize it.
pub fn _is_qweb_based_view_value(view_type: &str) -> bool {
    view_type == "kanban" || view_type == "card" || view_type == "calendar"
}

method! {
    /// `_is_qweb_based_view(view_type)` (ir_ui_view.py:2233).
    pub async fn _is_qweb_based_view(
        _recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let view_type: String = p.get("view_type", String::new())?;
        p.done()?;
        Ok(Ret::Value(Value::from(_is_qweb_based_view_value(&view_type))))
    }
}

// ---------------------------------------------------------------------------
// Generic and expression validation (ir_ui_view.py:2236-2509)
// ---------------------------------------------------------------------------

/// `_validate_attributes(node, name_manager, node_info)` (ir_ui_view.py:2236):
/// generic validation of node attributes.
pub async fn _validate_attributes<'d>(
    recs: &Records,
    node: XmlNode<'d>,
    node_info: &mut NodeInfo<'d>,
) -> OdooResult<()> {
    // python expression used for readonly, invisible, ... and thus are only
    // executed client side
    for attr in VIEW_MODIFIERS {
        if let Some(py_expression) = truthy(node.get(attr)) {
            Box::pin(_validate_expression(
                recs,
                node,
                py_expression,
                &format!("modifier '{attr}'"),
                node_info,
            ))
            .await?;
        }
    }

    for (attr, expr) in node.attrib() {
        if attr == "class" || attr == "t-att-class" || attr == "t-attf-class" {
            _validate_classes(recs, node, &expr).await?;
        } else if attr == "context" {
            let vnames = match get_expression_field_names(&expr) {
                Ok(vnames) => vnames,
                Err(e) => {
                    // 'Invalid context: â€œ%(expr)sâ€ is not a valid Python expression \n\n %(error)s'
                    return view_error(
                        recs,
                        format!(
                            "Invalid context: \u{201c}{expr}\u{201d} is not a valid Python \
                             expression \n\n {e}"
                        ),
                        None,
                    )
                    .await;
                }
            };
            if !vnames.is_empty() {
                // name_manager.must_have_fields(node, vnames, node_info, f"context ({expr})")
                let name_manager = nm_of(node_info)?;
                let snapshot = node_ref(&node)?;
                let vnames: Vec<String> = vnames.into_iter().collect();
                name_manager.must_have_fields(
                    &snapshot,
                    &vnames,
                    &nm_node_info(node_info),
                    v!(format!("context ({expr})")),
                )?;
            }
            // for key, val_ast in get_dict_asts(expr).items():
            for (key, val_ast) in get_dict_asts(&expr)? {
                if key == "group_by" {
                    // only in context
                    let group_by = match &val_ast {
                        Expr::Constant(Value::Str(group_by)) => group_by.clone(),
                        _ => {
                            // '"group_by" value must be a string %(attribute)s="%(value)s"'
                            return view_error(
                                recs,
                                format!("\"group_by\" value must be a string {attr}=\u{201c}{expr}\u{201d}"),
                                Some(&node),
                            )
                            .await;
                        }
                    };
                    let fname = group_by.split(':').next().unwrap_or("");
                    let name_manager = nm_of(node_info)?;
                    if !name_manager.model().class().fields.contains_key(fname) {
                        // 'Unknown field "%(field)s" in "group_by" value in
                        // %(attribute)s="%(value)s"'
                        return view_error(
                            recs,
                            format!(
                                "Unknown field \u{201c}{fname}\u{201d} in \"group_by\" value in \
                                 {attr}=\u{201c}{expr}\u{201d}"
                            ),
                            Some(&node),
                        )
                        .await;
                    }
                }
            }
        } else if attr == "col" || attr == "colspan" {
            // col check is mainly there for the tag 'group', but previous
            // check was generic in view form
            if expr.is_empty() || !expr.chars().all(|c| c.is_ascii_digit()) {
                // _('â€œ%(attribute)sâ€ value must be an integer (%(value)s)', ...)
                return view_error(
                    recs,
                    format!("\u{201c}{attr}\u{201d} value must be an integer ({expr})"),
                    Some(&node),
                )
                .await;
            }
        } else if attr.starts_with("decoration-") {
            let vnames = get_expression_field_names(&expr)?;
            if !vnames.is_empty() {
                // name_manager.must_have_fields(node, vnames, node_info, f"{attr}={expr!r}")
                let name_manager = nm_of(node_info)?;
                let snapshot = node_ref(&node)?;
                let vnames: Vec<String> = vnames.into_iter().collect();
                name_manager.must_have_fields(
                    &snapshot,
                    &vnames,
                    &nm_node_info(node_info),
                    v!(format!("{attr}={}", Value::from(expr).py_repr())),
                )?;
            }
        } else if attr == "data-bs-toggle" && expr == "tab" {
            if node.get("role") != Some("tab") {
                log_view_warning(
                    recs,
                    "tab link (data-bs-toggle=\"tab\") must have \"tab\" role".to_string(),
                    Some(&node),
                )
                .await?;
            }
            let aria_control = truthy(node.get("aria-controls")).or(truthy(node.get("t-att-aria-controls")));
            if aria_control.is_none() && truthy(node.get("t-attf-aria-controls")).is_none() {
                log_view_warning(
                    recs,
                    "tab link (data-bs-toggle=\"tab\") must have \"aria_control\" defined"
                        .to_string(),
                    Some(&node),
                )
                .await?;
            }
            if aria_control.map(|value| value.contains('#')).unwrap_or(false) {
                log_view_warning(
                    recs,
                    "aria-controls in tablink cannot contains \"#\"".to_string(),
                    Some(&node),
                )
                .await?;
            }
        } else if attr == "data-icon" {
            let description = format!(
                "A <{}> with data-icon attribute ({expr})",
                node.tag().unwrap_or_default(),
            );
            _validate_data_icon_accessibility(recs, node, &description).await?;
        } else if attr == "role" && (expr == "presentation" || expr == "none") {
            log_view_warning(
                recs,
                "A role cannot be `none` or `presentation`. All your elements must be \
                 accessible with screen readers, describe it."
                    .to_string(),
                Some(&node),
            )
            .await?;
        } else if attr == "group" {
            log_view_warning(
                recs,
                "attribute 'group' is not valid.  Did you mean 'groups'?".to_string(),
                Some(&node),
            )
            .await?;
        } else if tooltip_attr_re().is_match(&attr) {
            // _("Forbidden attribute used in arch (%s).", attr)
            return view_error(
                recs,
                format!("Forbidden attribute used in arch ({attr})."),
                Some(&node),
            )
            .await;
        } else if attr.starts_with("t-") {
            _validate_qweb_directive(recs, node, &attr, &node_info.view_type).await?;
            if comp_re().is_match(&expr) {
                return view_error(
                    recs,
                    "Forbidden use of `__comp__` in arch.".to_string(),
                    Some(&node),
                )
                .await;
            }
        }
    }
    Ok(())
}

/// `_validate_classes(node, expr)` (ir_ui_view.py:2323): validate the classes
/// present on node.
pub async fn _validate_classes<'d>(
    recs: &Records,
    node: XmlNode<'d>,
    expr: &str,
) -> OdooResult<()> {
    let classes: HashSet<&str> = expr.split(' ').collect();
    // Be careful: not always true if it is an expression
    let tag_value = node.tag().unwrap_or_default();
    let tag: &str = &tag_value;
    let role = node.get("role");

    if classes.contains("modal") && role != Some("dialog") {
        log_view_warning(
            recs,
            "\"modal\" class should only be used with \"dialog\" role".to_string(),
            Some(&node),
        )
        .await?;
    }
    if classes.contains("modal-header") && tag != "header" {
        log_view_warning(
            recs,
            "\"modal-header\" class should only be used in \"header\" tag".to_string(),
            Some(&node),
        )
        .await?;
    }
    if classes.contains("modal-body") && tag != "main" {
        log_view_warning(
            recs,
            "\"modal-body\" class should only be used in \"main\" tag".to_string(),
            Some(&node),
        )
        .await?;
    }
    if classes.contains("modal-footer") && tag != "footer" {
        log_view_warning(
            recs,
            "\"modal-footer\" class should only be used in \"footer\" tag".to_string(),
            Some(&node),
        )
        .await?;
    }
    if classes.contains("tab-pane") && role != Some("tabpanel") {
        log_view_warning(
            recs,
            "\"tab-pane\" class should only be used with \"tabpanel\" role".to_string(),
            Some(&node),
        )
        .await?;
    }
    if classes.contains("nav-tabs") && role != Some("tablist") {
        log_view_warning(
            recs,
            "A tab list with class nav-tabs must have role=\"tablist\"".to_string(),
            Some(&node),
        )
        .await?;
    }

    if classes.iter().any(|klass| klass.starts_with("alert-")) {
        if !matches!(role, Some("alert") | Some("alertdialog") | Some("status"))
            && !classes.contains("alert-link")
        {
            log_view_warning(
                recs,
                "An alert (class alert-*) must have an alert, alertdialog or status role \
                 or an alert-link class. Please use alert and alertdialog only for what \
                 expects to stop any activity to be read immediately."
                    .to_string(),
                Some(&node),
            )
            .await?;
        }
    }

    if classes.iter().any(|klass| klass.starts_with("btn")) {
        if matches!(tag, "a" | "button" | "select") {
            // fine
        } else if tag == "input"
            && matches!(node.get("type"), Some("button") | Some("submit") | Some("reset"))
        {
            // fine
        } else if classes.iter().any(|klass| {
            matches!(*klass, "btn-group" | "btn-toolbar" | "btn-addr")
        }) {
            // fine
        } else if tag == "field" && node.get("widget") == Some("url") {
            // fine
        } else {
            log_view_warning(
                recs,
                "A simili button must be in tag a/button/select or tag `input` with type \
                 button/submit/reset or have class in btn-group/btn-toolbar/btn-addr"
                    .to_string(),
                Some(&node),
            )
            .await?;
        }
    }
    Ok(())
}

/// `_validate_data_icon_accessibility(node, description)` (ir_ui_view.py:2378).
pub async fn _validate_data_icon_accessibility<'d>(
    recs: &Records,
    node: XmlNode<'d>,
    description: &str,
) -> OdooResult<()> {
    let valid_aria_attrs: Vec<String> = att_names("title")
        .into_iter()
        .chain(att_names("aria-label"))
        .chain(att_names("aria-labelledby"))
        .collect();
    let valid_t_attrs: [&str; 3] = ["t-value", "t-field", "t-out"];

    // Following or preceding text:
    // text<i class="oi" data-icon="..."/> or <i class="oi" data-icon="..."/>text
    let tail = node.tail().unwrap_or_default();
    let parent_text = node
        .getparent()
        .map(|parent| parent.text().unwrap_or_default())
        .unwrap_or_default();
    if !tail.trim().is_empty() || !parent_text.trim().is_empty() {
        return Ok(());
    }

    // Following or preceding text in span
    let has_text = |elem: Option<XmlNode<'d>>| -> bool {
        let Some(elem) = elem else { return false };
        if elem.tag().as_deref() == Some("span")
            && elem.text().map(|text| !text.is_empty()).unwrap_or(false)
        {
            return true;
        }
        if matches!(elem.tag().as_deref(), Some("field") | Some("label"))
            && truthy(elem.get("string")).is_some()
        {
            return true;
        }
        elem.tag().as_deref() == Some("t") && truthy(elem.get("t-out")).is_some()
    };
    if has_text(node.getnext()) || has_text(node.getprevious()) {
        return Ok(());
    }

    let has_title_or_aria_label = |node: XmlNode<'d>| -> bool {
        valid_aria_attrs.iter().any(|attr| truthy(node.get(attr)).is_some())
    };

    // Aria label can be on ancestors
    let mut ancestor = node.getparent();
    while let Some(current) = ancestor {
        if has_title_or_aria_label(current) {
            return Ok(());
        }
        ancestor = current.getparent();
    }

    if truthy(node.get("string")).is_some() {
        return Ok(());
    }

    // And we ignore all elements with describing in children
    fn contains_description<'d>(
        node: XmlNode<'d>,
        depth: i32,
        valid_t_attrs: &[&str],
        valid_aria_attrs: &[String],
    ) -> bool {
        if depth > 2 {
            // `_logger.warning('excessive depth in data-icon')` â€" the `log`
            // crate is not a dependency of the unit builds; the port uses the
            // `odoo` logger with the Python logger's name.
            odoo::logging::Logger::new("odoo.addons.base.models.ir_ui_view")
                .warning("excessive depth in data-icon");
        }
        if valid_t_attrs.iter().any(|attr| truthy(node.get(attr)).is_some()) {
            return true;
        }
        if valid_aria_attrs.iter().any(|attr| truthy(node.get(attr)).is_some()) {
            return true;
        }
        if matches!(node.tag().as_deref(), Some("label" | "field")) {
            return true;
        }
        if node.text().map(|text| !text.is_empty()).unwrap_or(false) {
            return true;
        }
        node.element_children()
            .iter()
            .any(|child| contains_description(*child, depth + 1, valid_t_attrs, valid_aria_attrs))
    }
    if contains_description(node, 0, &valid_t_attrs, &valid_aria_attrs) {
        return Ok(());
    }

    // '%s must have title in its tag, parents, descendants or have text'
    log_view_warning(
        recs,
        format!("{description} must have title in its tag, parents, descendants or have text"),
        Some(&node),
    )
    .await
}

/// `_validate_qweb_directive(node, directive, view_type)` (ir_ui_view.py:2432):
/// validate that the given qweb/owl directive is allowed for the view type.
pub async fn _validate_qweb_directive<'d>(
    recs: &Records,
    node: XmlNode<'d>,
    directive: &str,
    view_type: &str,
) -> OdooResult<()> {
    // Some views (e.g. kanban, form) generate owl templates from the archs.
    // However, we don't want to see owl directives directly written in archs.
    // There are exceptions though, e.g. the kanban arch defines qweb templates.
    let qweb_based = recs.call("_is_qweb_based_view", &[v!(view_type)], &Object::new()).await?;
    let Ret::Value(qweb_based) = qweb_based else {
        return Err(OdooError::internal(
            "_is_qweb_based_view did not return a value",
        ));
    };
    // Python matches every pattern with `re.match` â€" a prefix match â€" so the
    // plain names and `t-att.*` all behave like `starts_with`.
    const ALLOWED: [&str; 13] = [
        "t-name", "t-out", "t-set", "t-value", "t-if", "t-else", "t-elif", "t-foreach", "t-as",
        "t-key", "t-att", "t-call", "t-debug",
    ];
    let allowed = directive.starts_with("t-translation")
        || (qweb_based.is_truthy() && ALLOWED.iter().any(|prefix| directive.starts_with(prefix)));
    if !allowed {
        // _("Forbidden owl directive used in arch (%s).", directive)
        return view_error(
            recs,
            format!("Forbidden owl directive used in arch ({directive})."),
            Some(&node),
        )
        .await;
    }
    Ok(())
}

/// `_validate_expression(node, name_manager, py_expression, use, node_info)`
/// (ir_ui_view.py:2458).
pub async fn _validate_expression<'d>(
    recs: &Records,
    node: XmlNode<'d>,
    py_expression: &str,
    use_: &str,
    node_info: &NodeInfo<'d>,
) -> OdooResult<()> {
    if ["0", "false", "1", "true"].contains(&py_expression.to_lowercase().as_str()) {
        // most (~95%) elements are 1/True/0/False
        return Ok(());
    }
    let fnames = match get_expression_field_names(py_expression) {
        Ok(fnames) => fnames,
        Err(e) => {
            // _("Invalid %(use)s: â€œ%(expr)sâ€\n%(error)s", ...)
            return view_error(
                recs,
                format!("Invalid {use_}: \u{201c}{py_expression}\u{201d}\n{e}"),
                Some(&node),
            )
            .await;
        }
    };
    // name_manager.must_have_fields(node, fnames, node_info, f"{use} ({py_expression})")
    let name_manager = nm_of(node_info)?;
    let snapshot = node_ref(&node)?;
    let fnames: Vec<String> = fnames.into_iter().collect();
    name_manager.must_have_fields(
        &snapshot,
        &fnames,
        &nm_node_info(node_info),
        v!(format!("{use_} ({py_expression})")),
    )?;
    Ok(())
}

/// `_validate_domain_identifiers(node, name_manager, domain, use, target_model,
/// node_info)` (ir_ui_view.py:2469).
pub async fn _validate_domain_identifiers<'d>(
    recs: &Records,
    node: XmlNode<'d>,
    domain: &str,
    use_: &str,
    target_model: &str,
    node_info: &NodeInfo<'d>,
) -> OdooResult<()> {
    let (fnames, vnames) = match get_domain_value_names(&v!(domain)) {
        Ok(result) => result,
        Err(e) => {
            // _("Invalid %(use)s: â€œ%(expr)sâ€\n%(error)s", ...)
            return view_error(
                recs,
                format!("Invalid {use_}: \u{201c}{domain}\u{201d}\n{e}"),
                Some(&node),
            )
            .await;
        }
    };
    let _ = vnames;
    _check_field_paths(recs, node, &fnames, target_model, &format!("{use_} ({domain})")).await?;
    // name_manager.must_have_fields(node, vnames, node_info, f"{use} ({domain})")
    let name_manager = nm_of(node_info)?;
    let snapshot = node_ref(&node)?;
    let vnames: Vec<String> = vnames.into_iter().collect();
    name_manager.must_have_fields(
        &snapshot,
        &vnames,
        &nm_node_info(node_info),
        v!(format!("{use_} ({domain})")),
    )?;
    Ok(())
}

/// `_check_field_paths(node, field_paths, model_name, use)` (ir_ui_view.py:2479):
/// check whether the given field paths (dot-separated field names) correspond
/// to actual sequences of fields on the given model.
pub async fn _check_field_paths<'d>(
    recs: &Records,
    node: XmlNode<'d>,
    field_paths: &HashSet<String>,
    model_name: &str,
    use_: &str,
) -> OdooResult<()> {
    let registry = recs.env().registry();
    for field_path in field_paths {
        let names: Vec<&str> = field_path.split('.').collect();
        // Model = self.pool[model_name]
        let mut model: Option<Arc<odoo_orm::model_class::ModelClass>> =
            Some(registry.get_model(model_name)?);
        if names.first() == Some(&"parent") {
            continue;
        }
        for (index, name) in names.iter().enumerate() {
            let Some(class) = model.as_ref() else {
                // 'Non-relational field â€œ%(field)sâ€ in path â€œ%(field_path)sâ€ in %(use)s)'
                // Python indexes `names[index - 1]`, which wraps around for 0.
                let previous = if index == 0 { names[names.len() - 1] } else { names[index - 1] };
                return view_error(
                    recs,
                    format!(
                        "Non-relational field \u{201c}{previous}\u{201d} in path \
                         \u{201c}{field_path}\u{201d} in {use_})"
                    ),
                    Some(&node),
                )
                .await;
            };
            let Some(field) = class.field(name) else {
                // 'Unknown field "%(model)s.%(field)s" in %(use)s)'
                return view_error(
                    recs,
                    format!("Unknown field \"{}.{}\" in {use_})", class.name, name),
                    Some(&node),
                )
                .await;
            };
            if !field_description_searchable(field) {
                // 'Unsearchable field â€œ%(field)sâ€ in path â€œ%(field_path)sâ€ in %(use)s)'
                return view_error(
                    recs,
                    format!(
                        "Unsearchable field \u{201c}{name}\u{201d} in path \
                         \u{201c}{field_path}\u{201d} in {use_})"
                    ),
                    Some(&node),
                )
                .await;
            }
            // Model = self.pool.get(field.comodel_name) if field.relational else None
            model = if field.ty.is_relational() {
                registry.get(field.comodel().unwrap_or_default()).cloned()
            } else {
                None
            };
        }
    }
    Ok(())
}

/// Dispatch a `_validate_tag_*` call â€" the Rust stand-in for Python's
/// `getattr(self, f"_validate_tag_{tag}", None)` (ir_ui_view.py:1909).
/// Returns `Ok(true)` when a validator ran, `Ok(false)` when the tag has
/// none.
pub(crate) async fn dispatch_validate_tag<'d>(
    recs: &Records,
    model: &Records,
    node: XmlNode<'d>,
    node_info: &mut NodeInfo<'d>,
) -> OdooResult<bool> {
    let tag = node.tag().unwrap_or_default();
    match tag.as_str() {
        "form" => _validate_tag_form(recs, model, node, node_info).await?,
        "list" => _validate_tag_list(recs, model, node, node_info).await?,
        "graph" => _validate_tag_graph(recs, model, node, node_info).await?,
        "calendar" => _validate_tag_calendar(recs, model, node, node_info).await?,
        "search" => _validate_tag_search(recs, model, node, node_info).await?,
        "field" => _validate_tag_field(recs, model, node, node_info).await?,
        "filter" => _validate_tag_filter(recs, model, node, node_info).await?,
        "button" => _validate_tag_button(recs, model, node, node_info).await?,
        "groupby" => _validate_tag_groupby(recs, model, node, node_info).await?,
        "searchpanel" => _validate_tag_searchpanel(recs, model, node, node_info).await?,
        "label" => _validate_tag_label(recs, model, node, node_info).await?,
        "page" => _validate_tag_page(recs, model, node, node_info).await?,
        "img" => _validate_tag_img(recs, model, node, node_info).await?,
        "a" => _validate_tag_a(recs, model, node, node_info).await?,
        "ul" => _validate_tag_ul(recs, model, node, node_info).await?,
        "div" => _validate_tag_div(recs, model, node, node_info).await?,
        _ => return Ok(false),
    }
    Ok(true)
}

// ---------------------------------------------------------------------------
// Tests: expectations from `base/tests/test_ir_ui_view.py` where they do not
// need a database (CompRegexTest, and the raise/warning messages of the
// validators). The warnings go through the `_log_view_warning` stub of the
// fixture (`testutil`), which captures the messages.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::FieldDef;
    use odoo_tools::set_expression::universal_union;
    use super::super::testutil;

    fn node_info(validate: bool) -> NodeInfo<'static> {
        NodeInfo {
            view_type: "search".to_string(),
            editable: false,
            validate,
            mobile: false,
            model_groups: universal_union(),
            view_groups: universal_union(),
            // the fixtures register the NameManager-taking calls as stubs, the
            // validators pull the manager from the node_info -- None keeps the
            // helper usable for the validators that need no manager
            name_manager: None,
            children: None,
        }
    }

    fn parse(text: &str) -> odoo_tools::xml_utils::tree::XmlTree {
        odoo_tools::xml_utils::tree::XmlTree::parse_str(text).unwrap()
    }

    /// The captured `_log_view_warning` messages of the fixture.
    fn logged() -> Vec<String> {
        testutil::take_logged()
    }

    async fn check_node<'d>(
        recs: &Records,
        model: &Records,
        arch: &'d str,
        validate: bool,
    ) -> OdooResult<()> {
        let tree = parse(arch);
        let node = tree.root_element().unwrap();
        let mut info = node_info(validate);
        dispatch_validate_tag(recs, model, node, &mut info).await.map(|_| ())
    }

    /// CompRegexTest.test_comp_regex (test_ir_ui_view.py:5392).
    #[test]
    fn test_comp_regex() {
        let none = ["", "__comp__2", "__comp___that", "a__comp__"];
        for text in none {
            assert!(!comp_re().is_match(text), "{text:?} must not match");
        }
        let some = [
            "__comp__",
            "__comp__ ",
            " __comp__ ",
            "__comp__.props",
            "__comp__ .props",
            "__comp__['props']",
            "__comp__ ['props']",
            "__comp__[\"props\"]",
            "__comp__ [\"props\"]",
            "    __comp__     [\"props\"]    ",
            "record ? __comp__ : false",
            "!__comp__.props.resId",
            "{{ __comp__ }}",
        ];
        for text in some {
            assert!(comp_re().is_match(text), "{text:?} must match");
        }
    }

    /// `_validate_tag_form` does nothing (ir_ui_view.py:1926).
    #[test]
    fn test_validate_tag_form_is_noop() {
        testutil::block_on(async {
        let recs = testutil::view_recs();
        let model = testutil::model_recs(vec![]);
        let tree = parse("<form/>");
        let node = tree.root_element().unwrap();
        _validate_tag_form(&recs, &model, node, &node_info(true)).await.unwrap();
        });
    }

    /// `_validate_tag_list`: the editable attribute and the allowed child
    /// tags (ir_ui_view.py:1929).
    #[test]
    fn test_validate_tag_list() {
        testutil::block_on(async {
        let recs = testutil::view_recs();
        let model = testutil::model_recs(vec![]);

        // a comment child is allowed, unknown tags are not
        check_node(&recs, &model, "<list><!-- c --><field name=\"a\"/></list>", true)
            .await
            .unwrap();
        let err = check_node(&recs, &model, "<list><div/></list>", true).await.unwrap_err();
        assert!(
            err.to_string().contains("List child can only have one of"),
            "{err}"
        );
        assert!(err.to_string().contains("header, column"), "{err}");
        assert!(err.to_string().contains("not div"), "{err}");

        // the editable attribute
        let err = check_node(&recs, &model, "<list editable=\"yes\"/>", true).await.unwrap_err();
        assert!(
            err.to_string().contains("must be \"top\" or \"bottom\""),
            "{err}"
        );
        check_node(&recs, &model, "<list editable=\"bottom\"><field name=\"a\"/></list>", true)
            .await
            .unwrap();

        // not validating skips both checks
        check_node(&recs, &model, "<list editable=\"yes\"><div/></list>", false).await.unwrap();
        });
    }

    /// `_validate_tag_graph` (ir_ui_view.py:1952).
    #[test]
    fn test_validate_tag_graph() {
        testutil::block_on(async {
        let recs = testutil::view_recs();
        let model = testutil::model_recs(vec![]);

        check_node(&recs, &model, "<graph><field name=\"a\"/></graph>", true).await.unwrap();
        let err = check_node(&recs, &model, "<graph><label for=\"x\"/></graph>", true)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("A <graph> can only contains <field>"), "{err}");
        // not validating skips the check
        check_node(&recs, &model, "<graph><div/></graph>", false).await.unwrap();
        });
    }

    /// `_validate_tag_page` (ir_ui_view.py:2180).
    #[test]
    fn test_validate_tag_page() {
        testutil::block_on(async {
        let recs = testutil::view_recs();
        let model = testutil::model_recs(vec![]);

        check_node(&recs, &model, "<page/>", true).await.unwrap_err();
        let tree = parse("<notebook><page/></notebook>");
        let page = tree.root_element().unwrap().iter_tag("page").remove(0);
        _validate_tag_page(&recs, &model, page, &node_info(true)).await.unwrap();
        // not validating skips the check
        check_node(&recs, &model, "<page/>", false).await.unwrap();
        });
    }

    /// `_validate_tag_searchpanel` (ir_ui_view.py:2160).
    #[test]
    fn test_validate_tag_searchpanel() {
        testutil::block_on(async {
        let recs = testutil::view_recs();
        let model = testutil::model_recs(vec![]);

        check_node(
            &recs,
            &model,
            "<searchpanel><field name=\"a\" select=\"multi\" domain=\"[('x','=','y')]\"/></searchpanel>",
            true,
        )
        .await
        .unwrap();
        let err = check_node(
            &recs,
            &model,
            "<searchpanel><field name=\"a\" domain=\"[('x','=','y')]\"/></searchpanel>",
            true,
        )
        .await
        .unwrap_err();
        assert!(
            err.to_string().contains("Searchpanel item with select multi cannot have a domain"),
            "{err}"
        );
        });
    }

    /// `_validate_tag_label` raises when `for` is missing (ir_ui_view.py:2168).
    #[test]
    fn test_validate_tag_label() {
        testutil::block_on(async {
        let recs = testutil::view_recs();
        let model = testutil::model_recs(vec![]);

        let err = check_node(&recs, &model, "<label/>", true).await.unwrap_err();
        assert!(err.to_string().contains("Label tag must contain a \"for\""), "{err}");
        assert!(err.to_string().contains("o_form_label"), "{err}");
        // not validating skips everything
        check_node(&recs, &model, "<label/>", false).await.unwrap();
        });
    }

    /// With `for`, the label validator reaches the NameManager only
    /// (ir_ui_view.py:2178): `must_have_name` is called -- the fixtures carry
    /// no NameManager in the `node_info`, and the call says so.
    #[test]
    #[should_panic(expected = "node_info carries no name_manager")]
    fn test_validate_tag_label_for_needs_name_manager() {
        testutil::block_on(async {
            let recs = testutil::view_recs();
            let model = testutil::model_recs(vec![]);
            check_node(&recs, &model, "<label for=\"x\"/>", true).await.unwrap();
        });
    }

    /// `_validate_tag_img` / `_validate_tag_a` warnings (ir_ui_view.py:2186-2195).
    #[test]
    fn test_validate_tag_img_and_a() {
        testutil::block_on(async {
        let recs = testutil::view_recs();
        let model = testutil::model_recs(vec![]);

        check_node(&recs, &model, "<img/>", true).await.unwrap();
        assert_eq!(logged(), vec!["<img> tag must contain an alt attribute"]);

        check_node(&recs, &model, "<img alt=\"an icon\"/>", true).await.unwrap();
        assert!(logged().is_empty());
        check_node(&recs, &model, "<img t-att-alt=\"alt_expr\"/>", true).await.unwrap();
        assert!(logged().is_empty());

        check_node(&recs, &model, "<a class=\"btn btn-primary\"/>", true).await.unwrap();
        assert_eq!(logged(), vec!["\"<a>\" tag with \"btn\" class must have \"button\" role"]);
        check_node(&recs, &model, "<a class=\"btn\" role=\"button\"/>", true).await.unwrap();
        assert!(logged().is_empty());
        });
    }

    /// `_check_dropdown_menu` / `_check_progress_bar` (ir_ui_view.py:2211-2231).
    #[test]
    fn test_check_dropdown_menu_and_progress_bar() {
        testutil::block_on(async {
        let recs = testutil::view_recs();

        _check_dropdown_menu(&recs, parse("<div class=\"dropdown-menu\"/>").root_element().unwrap())
            .await
            .unwrap();
        assert_eq!(logged(), vec!["dropdown-menu class must have menu role"]);
        _check_dropdown_menu(
            &recs,
            parse("<div class=\"dropdown-menu\" role=\"menu\"/>").root_element().unwrap(),
        )
        .await
        .unwrap();
        assert!(logged().is_empty());
        // no dropdown-menu class: nothing logged
        _check_dropdown_menu(&recs, parse("<div/>").root_element().unwrap()).await.unwrap();
        assert!(logged().is_empty());

        let bar = "<div class=\"o_progressbar\" role=\"progressbar\" aria-valuenow=\"1\" \
                   aria-valuemin=\"0\" aria-valuemax=\"10\"/>";
        _check_progress_bar(&recs, parse(bar).root_element().unwrap()).await.unwrap();
        assert!(logged().is_empty());

        let bare_tree = parse("<div class=\"o_progressbar\"/>");
        let bare = bare_tree.root_element().unwrap();
        _check_progress_bar(&recs, bare).await.unwrap();
        assert_eq!(
            logged(),
            vec![
                "o_progressbar class must have progressbar role",
                "o_progressbar class must have aria-valuenow attribute",
                "o_progressbar class must have aria-valuemin attribute",
                // the typo is in the Python source
                "o_progressbar class must have aria-valuemaxattribute",
            ]
        );
        });
    }

    /// `_validate_classes` (ir_ui_view.py:2323).
    #[test]
    fn test_validate_classes() {
        testutil::block_on(async {
        let recs = testutil::view_recs();

        let cases: [(&str, &str, bool); 9] = [
            // (node, class expression, expect no warning)
            ("<div/>", "modal", false),
            ("<div role=\"dialog\"/>", "modal", true),
            ("<header/>", "modal-header", true),
            ("<div/>", "modal-header", false),
            ("<main/>", "modal-body", true),
            ("<footer/>", "modal-footer", true),
            ("<div role=\"tabpanel\"/>", "tab-pane", true),
            ("<div role=\"tablist\"/>", "nav-tabs", true),
            ("<div/>", "alert-warning alert-link", true),
        ];
        for (arch, expr, clean) in cases {
            _validate_classes(&recs, parse(arch).root_element().unwrap(), expr).await.unwrap();
            let messages = logged();
            assert_eq!(messages.is_empty(), clean, "{arch} {expr}: {messages:?}");
        }

        // alert without role and without alert-link
        _validate_classes(&recs, parse("<div/>").root_element().unwrap(), "alert-danger")
            .await
            .unwrap();
        assert!(logged()[0].starts_with("An alert (class alert-*)"));

        // simili buttons
        _validate_classes(&recs, parse("<span/>").root_element().unwrap(), "btn")
            .await
            .unwrap();
        assert!(logged()[0].starts_with("A simili button must be in tag"));
        _validate_classes(&recs, parse("<a/>").root_element().unwrap(), "btn")
            .await
            .unwrap();
        assert!(logged().is_empty());
        _validate_classes(&recs, parse("<input type=\"submit\"/>").root_element().unwrap(), "btn")
            .await
            .unwrap();
        assert!(logged().is_empty());
        _validate_classes(&recs, parse("<div/>").root_element().unwrap(), "btn-toolbar")
            .await
            .unwrap();
        assert!(logged().is_empty());
        _validate_classes(
            &recs,
            parse("<field widget=\"url\"/>").root_element().unwrap(),
            "btn",
        )
        .await
        .unwrap();
        assert!(logged().is_empty());
        });
    }

    /// `_validate_data_icon_accessibility` (ir_ui_view.py:2378).
    #[test]
    fn test_validate_data_icon_accessibility() {
        testutil::block_on(async {
        let recs = testutil::view_recs();

        // a bare icon must be reported
        _validate_data_icon_accessibility(
            &recs,
            parse("<root><i data-icon=\"fa-times\"/></root>").root_element().unwrap().iter_tag("i").remove(0),
            "A <i> with data-icon attribute (fa-times)",
        )
        .await
        .unwrap();
        assert_eq!(
            logged(),
            vec!["A <i> with data-icon attribute (fa-times) must have title in its tag, \
                  parents, descendants or have text"]
        );

        // an aria-label on the node itself is enough
        _validate_data_icon_accessibility(
            &recs,
            parse("<root><i data-icon=\"x\" aria-label=\"Close\"/></root>")
                .root_element()
                .unwrap()
                .iter_tag("i")
                .remove(0),
            "desc",
        )
        .await
        .unwrap();
        assert!(logged().is_empty());

        // an aria-label on an ancestor is enough
        _validate_data_icon_accessibility(
            &recs,
            parse("<root aria-label=\"Close\"><i data-icon=\"x\"/></root>")
                .root_element()
                .unwrap()
                .iter_tag("i")
                .remove(0),
            "desc",
        )
        .await
        .unwrap();
        assert!(logged().is_empty());

        // surrounding text is enough
        _validate_data_icon_accessibility(
            &recs,
            parse("<root><i data-icon=\"x\"/>Close</root>")
                .root_element()
                .unwrap()
                .iter_tag("i")
                .remove(0),
            "desc",
        )
        .await
        .unwrap();
        assert!(logged().is_empty());

        // a field child describes the icon
        _validate_data_icon_accessibility(
            &recs,
            parse("<root><i data-icon=\"x\"><field name=\"a\"/></i></root>")
                .root_element()
                .unwrap()
                .iter_tag("i")
                .remove(0),
            "desc",
        )
        .await
        .unwrap();
        assert!(logged().is_empty());
        });
    }

    /// `_validate_qweb_directive` (ir_ui_view.py:2432).
    #[test]
    fn test_validate_qweb_directive() {
        testutil::block_on(async {
        let recs = testutil::view_recs();
        let tree = parse("<div/>");
        let node = tree.root_element().unwrap();

        // t-translation is always allowed
        _validate_qweb_directive(&recs, node, "t-translation", "form").await.unwrap();
        // plain owl directives are forbidden in a form
        let err = _validate_qweb_directive(&recs, node, "t-name", "form").await.unwrap_err();
        assert!(err.to_string().contains("Forbidden owl directive used in arch (t-name)."), "{err}");
        // ... but allowed in qweb based views
        for directive in ["t-name", "t-out", "t-if", "t-att-x", "t-att", "t-call", "t-debug"] {
            _validate_qweb_directive(&recs, node, directive, "kanban").await.unwrap();
        }
        // t-att matches by prefix like re.match("t-att.*", ...)
        _validate_qweb_directive(&recs, node, "t-attf-foo", "kanban").await.unwrap();
        // still forbidden families in kanban
        let err = _validate_qweb_directive(&recs, node, "t-esc", "kanban").await.unwrap_err();
        assert!(err.to_string().contains("Forbidden owl directive"), "{err}");
        });
    }

    /// `_validate_attributes` (ir_ui_view.py:2236): the raise paths.
    #[test]
    fn test_validate_attributes_raises() {
        testutil::block_on(async {
        let recs = testutil::view_recs();

        // col / colspan must be integers
        let err = check_attr(&recs, "<group col=\"x\"/>", true).await.unwrap_err();
        assert!(err.to_string().contains("value must be an integer (x)"), "{err}");
        check_attr(&recs, "<group colspan=\"3\"/>", true).await.unwrap();
        check_attr(&recs, "<group col=\"0\"/>", true).await.unwrap();

        // forbidden tooltip attributes â€" the Python pattern requires the
        // `-template` / `-info` suffix, plain `data-tooltip` is allowed
        check_attr(&recs, "<div data-tooltip=\"x\"/>", true).await.unwrap();
        let err = check_attr(&recs, "<div data-tooltip-template=\"x\"/>", true).await.unwrap_err();
        assert!(
            err.to_string().contains("Forbidden attribute used in arch (data-tooltip-template)."),
            "{err}"
        );
        let err = check_attr(&recs, "<div t-att-data-tooltip-info=\"x\"/>", true).await.unwrap_err();
        assert!(
            err.to_string().contains("Forbidden attribute used in arch (t-att-data-tooltip-info)."),
            "{err}"
        );

        // forbidden owl directives in a form view
        let err = check_attr_view(&recs, "<div t-magic=\"1\"/>", "form", true).await.unwrap_err();
        assert!(err.to_string().contains("Forbidden owl directive used in arch (t-magic)."), "{err}");

        // forbidden __comp__ in dynamic attributes
        let err = check_attr_view(&recs, "<div t-if=\"__comp__ \"/>", "kanban", true).await.unwrap_err();
        assert!(err.to_string().contains("Forbidden use of `__comp__` in arch."), "{err}");

        // attribute warnings
        check_attr(&recs, "<div data-bs-toggle=\"tab\"/>", true).await.unwrap();
        assert_eq!(logged(), vec![
            "tab link (data-bs-toggle=\"tab\") must have \"tab\" role",
            "tab link (data-bs-toggle=\"tab\") must have \"aria_control\" defined",
        ]);
        check_attr(&recs, "<div role=\"none\"/>", true).await.unwrap();
        assert_eq!(logged(), vec![
            "A role cannot be `none` or `presentation`. All your elements must be accessible \
             with screen readers, describe it."
        ]);
        check_attr(&recs, "<div group=\"x\"/>", true).await.unwrap();
        assert_eq!(logged(), vec!["attribute 'group' is not valid.  Did you mean 'groups'?"]);

        // trivial modifier expressions pass without touching the NameManager
        check_attr(&recs, "<field invisible=\"1\" readonly=\"False\"/>", true).await.unwrap();
        assert!(logged().is_empty());

        // invalid modifier expression
        let err = check_attr(&recs, "<field readonly=\"1 +\"/>", true).await.unwrap_err();
        assert!(err.to_string().contains("Invalid modifier 'readonly'"), "{err}");
        });
    }

    /// Non-trivial modifier expressions reach the NameManager
    /// (ir_ui_view.py:2467): `must_have_fields` is called with the parsed
    /// names -- the fixtures carry no NameManager in the `node_info`, and the
    /// call says so (the real traversal runs inside `_validate_view`).
    #[test]
    #[should_panic(expected = "node_info carries no name_manager")]
    fn test_validate_attributes_modifier_needs_name_manager() {
        testutil::block_on(async {
            let recs = testutil::view_recs();
            check_attr(&recs, "<field invisible=\"b == 'c'\"/>", true).await.unwrap();
        });
    }

    /// decoration-* expressions reach the NameManager with the parsed names
    /// (ir_ui_view.py:2288) -- same fixture shape as the modifiers above.
    #[test]
    #[should_panic(expected = "node_info carries no name_manager")]
    fn test_validate_attributes_decoration_needs_name_manager() {
        testutil::block_on(async {
            let recs = testutil::view_recs();
            check_attr(&recs, "<div decoration-info=\"state == 'x'\"/>", true).await.unwrap();
        });
    }

    /// a `context` attribute's `group_by` reaches the model field lookup
    /// (ir_ui_view.py:2268) -- the fixture carries no NameManager
    #[test]
    #[should_panic(expected = "node_info carries no name_manager")]
    fn test_validate_attributes_context_group_by_needs_name_manager() {
        testutil::block_on(async {
            let recs = testutil::view_recs();
            check_attr(&recs, "<field context=\"{'group_by': 'date:month'}\"/>", true).await.unwrap();
        });
    }

    /// a `context` with a non-string `group_by` value is refused before the
    /// model lookup (ir_ui_view.py:2260)
    #[test]
    fn test_validate_attributes_group_by_must_be_a_string() {
        testutil::block_on(async {
            let recs = testutil::view_recs();
            let err = check_attr(&recs, "<field context=\"{'group_by': 1}\"/>", true).await.unwrap_err();
            assert!(err.to_string().contains("\"group_by\" value must be a string"), "{err}");
        });
    }

    /// `_validate_attributes` on a node with one attribute (helper).
    async fn check_attr<'a>(
        recs: &'a Records,
        arch: &'a str,
        validate: bool,
    ) -> OdooResult<()> {
        check_attr_view(recs, arch, "search", validate).await
    }

    /// `_validate_attributes` with an explicit view type.
    async fn check_attr_view<'a>(
        recs: &'a Records,
        arch: &'a str,
        view_type: &'static str,
        validate: bool,
    ) -> OdooResult<()> {
        let tree = parse(arch);
        let node = tree.root_element().unwrap();
        let mut info = node_info(validate);
        info.view_type = view_type.to_string();
        _validate_attributes(recs, node, &mut info).await
    }

    /// `_validate_tag_filter` (ir_ui_view.py:2036): the date field checks and
    /// the default_period validation.
    #[test]
    fn test_validate_tag_filter() {
        testutil::block_on(async {
        let recs = testutil::view_recs();
        let fields = vec![
            FieldDef::date("date_field"),
            FieldDef::datetime("datetime_field"),
            // an unsearchable date field (`_description_searchable` is false)
            FieldDef::date("hidden_date").store(false),
            FieldDef::char("char_field"),
        ];
        let model = testutil::model_recs(fields);

        // a date attribute on a date field is fine
        check_node(
            &recs,
            &model,
            "<filter date=\"date_field\" default_period=\"month\"/>",
            true,
        )
        .await
        .unwrap();
        assert!(logged().is_empty());

        // relative / quarter periods and custom_* options are accepted
        check_node(
            &recs,
            &model,
            "<filter date=\"date_field\" default_period=\"this_quarter,first_quarter,month-3,custom_x\">\
             <filter name=\"x\"/></filter>",
            true,
        )
        .await
        .unwrap();

        // an invalid period
        let err = check_node(
            &recs,
            &model,
            "<filter date=\"date_field\" default_period=\"bogus\"/>",
            true,
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("Invalid default period bogus for date filter"), "{err}");

        // end_date requires date
        let err = check_node(&recs, &model, "<filter end_date=\"datetime_field\"/>", true)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("requires a \"date\" attribute"), "{err}");

        // a non-date field in date
        let err = check_node(&recs, &model, "<filter date=\"char_field\"/>", true)
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("must be a date or datetime field"),
            "{err}"
        );

        // unsearchable date field
        let err = check_node(
            &recs,
            &model,
            "<filter date=\"hidden_date\"/>",
            true,
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("Unsearchable field"), "{err}");

        // unknown field
        let err = check_node(&recs, &model, "<filter date=\"nope\"/>", true).await.unwrap_err();
        assert!(
            err.to_string().contains("does not exist in model \"test.model\""),
            "{err}"
        );

        // not validating skips everything
        check_node(&recs, &model, "<filter date=\"nope\" default_period=\"bogus\"/>", false)
            .await
            .unwrap();
        });
    }

    /// `_validate_tag_button` (ir_ui_view.py:2081).
    #[test]
    fn test_validate_tag_button() {
        testutil::block_on(async {
        let recs = testutil::view_recs();
        let model = testutil::button_model_recs();

        // specials
        check_node(&recs, &model, "<button special=\"cancel\"/>", true).await.unwrap();
        let err = check_node(&recs, &model, "<button special=\"bogus\"/>", true).await.unwrap_err();
        assert!(err.to_string().contains("Invalid special 'bogus' in button"), "{err}");

        // other types are skipped entirely
        check_node(&recs, &model, "<button type=\"string\" name=\"nope\"/>", true).await.unwrap();
        check_node(&recs, &model, "<button type=\"object\"/>", true).await.unwrap();

        // unknown object action
        let err = check_node(
            &recs,
            &model,
            "<button type=\"object\" name=\"action_missing\"/>",
            true,
        )
        .await
        .unwrap_err();
        assert!(
            err.to_string().contains("action_missing is not a valid action on test.model"),
            "{err}"
        );

        // private object action
        let err = check_node(
            &recs,
            &model,
            "<button type=\"object\" name=\"_private_action\"/>",
            true,
        )
        .await
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("_private_action on test.model is private and cannot be called from a button"),
            "{err}"
        );

        // a valid object action reaches the inspect.signature gap â€" covered by
        // `test_validate_tag_button_object_action_reaches_todo` below (a
        // `todo!` panics instead of returning an error).

        // icon accessibility runs for buttons without special/type
        check_node(&recs, &model, "<button icon=\"fa-times\"/>", true).await.unwrap();
        assert!(logged()[0].contains("A button with icon attribute (fa-times)"));
        });
    }

    /// A valid object action reaches `has_action` (ir_ui_view.py:2118) after
    /// the public-method checks: the fixture carries no NameManager in the
    /// `node_info`, and the call says so (the real traversal runs inside
    /// `_validate_view`).
    #[test]
    #[should_panic(expected = "node_info carries no name_manager")]
    fn test_validate_tag_button_object_action_needs_name_manager() {
        testutil::block_on(async {
            let recs = testutil::view_recs();
            let model = testutil::button_model_recs();
            check_node(&recs, &model, "<button type=\"object\" name=\"action_ok\"/>", true)
                .await
                .unwrap();
        });
    }

    /// `_check_field_paths` (ir_ui_view.py:2479).
    #[test]
    fn test_check_field_paths() {
        testutil::block_on(async {
        let recs = testutil::registry_recs();
        let tree = parse("<field/>");
        let node = tree.root_element().unwrap();

        let paths = |paths: &[&str]| -> HashSet<String> { paths.iter().map(|p| p.to_string()).collect() };

        // a valid dotted path through the many2one
        _check_field_paths(&recs, node, &paths(&["partner_id.name"]), "m1", "use").await.unwrap();
        // a direct field
        _check_field_paths(&recs, node, &paths(&["name"]), "m1", "use").await.unwrap();
        // `parent` paths are skipped
        _check_field_paths(&recs, node, &paths(&["parent.name"]), "m1", "use").await.unwrap();

        // unknown field on the comodel
        let err = _check_field_paths(&recs, node, &paths(&["partner_id.nope"]), "m1", "domain of x")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Unknown field \"m2.nope\" in domain of x)"), "{err}");

        // non-relational field mid-path (Python indexes names[index-1])
        let err = _check_field_paths(&recs, node, &paths(&["name.x"]), "m1", "use").await.unwrap_err();
        assert!(
            err.to_string().contains("Non-relational field \u{201c}name\u{201d} in path \u{201c}name.x\u{201d}"),
            "{err}"
        );

        // unsearchable field
        let err = _check_field_paths(&recs, node, &paths(&["hidden"]), "m1", "use").await.unwrap_err();
        assert!(
            err.to_string().contains("Unsearchable field \u{201c}hidden\u{201d}"),
            "{err}"
        );

        // unknown top-level field
        let err = _check_field_paths(&recs, node, &paths(&["nope"]), "m1", "use").await.unwrap_err();
        assert!(err.to_string().contains("Unknown field \"m1.nope\""), "{err}");
        });
    }

    /// `_validate_domain_identifiers` (ir_ui_view.py:2469): the invalid
    /// domain raises.
    #[test]
    fn test_validate_domain_identifiers() {
        testutil::block_on(async {
        let recs = testutil::registry_recs();
        let tree = parse("<field/>");
        let node = tree.root_element().unwrap();

        let err = _validate_domain_identifiers(&recs, node, "[('name", "domain of x", "m1", &node_info(true))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Invalid domain of x"), "{err}");
        });
    }

    /// A valid domain walks the field paths, then reaches the NameManager
    /// (ir_ui_view.py:2477): `must_have_fields` is called -- the fixtures
    /// carry no NameManager in the `node_info`, and the call says so.
    #[test]
    #[should_panic(expected = "node_info carries no name_manager")]
    fn test_validate_domain_identifiers_valid_needs_name_manager() {
        testutil::block_on(async {
            let recs = testutil::registry_recs();
            let tree = parse("<field/>");
            let node = tree.root_element().unwrap();
            _validate_domain_identifiers(&recs, node, "[('name','=','x')]", "domain of x", "m1", &node_info(true))
                .await
                .unwrap();
        });
    }

    /// `_validate_view` (ir_ui_view.py:1846): the root tag and model checks.
    #[test]
    fn test_validate_view_checks() {
        testutil::block_on(async {
        let recs = testutil::view_recs_single();
        let tree = parse("<list/>");
        let node = tree.root_element().unwrap();

        // root node must match the view type
        let err = _validate_view(&recs, node, "res.partner", Some("form"), true, None)
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("The root node of a form view should be a <form>, not a <list>"),
            "{err}"
        );

        // matching tag passes the first check, unknown model raises
        let err = _validate_view(&recs, node, "nope.model", Some("list"), true, None)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Model not found: nope.model"), "{err}");
        });
    }

    /// A known model reaches the traversal: `_validate_view` now runs
    /// (ir_ui_view.py:1870-1920); the fixture registry carries no `res.groups`
    /// for the group definitions of the traversal, which is the first thing
    /// the loop needs (`env['res.groups']._get_group_definitions()`).
    #[test]
    #[should_panic(expected = "\"res.groups\" not found in registry")]
    fn test_validate_view_checks_known_model_traverses() {
        testutil::block_on(async {
            let recs = testutil::view_recs_single();
            let tree = parse("<list/>");
            let node = tree.root_element().unwrap();
            let _ = _validate_view(&recs, node, "m1", Some("list"), true, None).await;
        });
    }
}
