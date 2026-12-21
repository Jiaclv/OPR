//! Port of `odoo/addons/base/models/ir_ui_view.py` lines 1460-1840
//! (unit base-ir-ui-view-2): the view postprocessing of the second part of
//! `IrUiView` — `_postprocess_view`, the per-tag postprocessors and the
//! editability helpers.
//!
//! The Python tag helpers take `name_manager` and `node_info` dicts; the
//! port passes the model recordset where Python only uses
//! `name_manager.model`, the [`NodeInfo`][super::NodeInfo] struct for the
//! dict, and `todo!`s every statement that touches the NameManager itself
//! (unit base-ir-ui-view-base).

use std::collections::HashMap;

use odoo::prelude::*;
use odoo_orm::fields::{FieldArgs, FieldDef, FieldType, SelectionSpec};
use odoo_orm::prelude::*;
use odoo_tools::set_expression::SetDefinitions;
use odoo_tools::view_validation::get_expression_field_names;
use odoo_tools::xml_utils::tree::XmlNode;

use super::{view_error, NodeInfo, VIEW_MODIFIERS};

// ---------------------------------------------------------------------------
// _postprocess_view (ir_ui_view.py:1460-1554)
// ---------------------------------------------------------------------------

/// `_postprocess_view(node, model_name, editable=True, node_info=None,
/// **options)` (ir_ui_view.py:1460): process the given architecture, modifying
/// it in-place to add and remove stuff. Python returns the processed
/// architecture's NameManager; the port cannot return it yet (the NameManager
/// type lives in unit base-ir-ui-view-base), hence the `todo!` below.
pub async fn _postprocess_view<'d>(
    recs: &Records,
    node: XmlNode<'d>,
    model_name: &str,
    editable: bool,
    _node_info: Option<&NodeInfo<'d>>,
    _options: &Object,
) -> OdooResult<()> {
    let root = node;
    let _ = editable;

    // if model_name not in self.env: self._raise_view_error(...)
    if !recs.env().contains_model(model_name) {
        return view_error(recs, format!("Model not found: {model_name}"), Some(&root)).await;
    }
    let model = recs.env().model(model_name);
    let _ = model;

    // group_definitions = self.env['res.groups']._get_group_definitions()
    todo!(
        "TODO(port): ir_ui_view.py:1476 uses res.groups._get_group_definitions returning \
         SetDefinitions — not expressible as Ret (unit base-access)"
    );
}

/// `_get_access_groups(group_definitions, model_name)` (ir_ui_view.py:1556):
/// the group expression object representing the users who can perform
/// ``operation`` on model ``model_name``. Python receives the
/// `SetDefinitions` of `res.groups`; the port takes it as a tool type.
pub async fn _get_access_groups(
    recs: &Records,
    group_definitions: &SetDefinitions,
    model_name: &str,
) -> OdooResult<odoo_tools::set_expression::Union> {
    // groups = self.env['ir.access']._get_groups_with_access(model_name, 'read')
    let groups = recs
        .model("ir.access")
        .call("_get_groups_with_access", &[v!(model_name), v!("read")], &Object::new())
        .await?;
    let Ret::Records(groups) = groups else {
        return Err(OdooError::internal(
            "_get_groups_with_access did not return a recordset",
        ));
    };
    // return group_definitions.from_ids(groups._ids) — keep_subsets=True
    let ids = groups.int_ids()?;
    group_definitions.from_ids(&ids, true)
}

/// `_add_missing_fields(node, name_manager)` (ir_ui_view.py:1563): add the
/// fields required for evaluating expressions in the view given by ``node``.
/// The whole body works on the NameManager accumulators.
pub async fn _add_missing_fields<'d>(recs: &Records, node: XmlNode<'d>) -> OdooResult<()> {
    let _ = (recs, node);
    todo!(
        "TODO(port): ir_ui_view.py:1566 uses NameManager.get_missing_fields/available_fields \
         (unit base-ir-ui-view-base)"
    );
}

/// `_postprocess_on_change(arch, model)` (ir_ui_view.py:1611): add the
/// attribute on_change="1" on fields that are dependencies of computed
/// fields on the same view.
pub async fn _postprocess_on_change<'d>(
    recs: &Records,
    arch: XmlNode<'d>,
    model: &Records,
) -> OdooResult<()> {
    // map each field object to its corresponding nodes in arch. Python keys
    // the map by field object; the port keys it by (model name, field name).
    let mut field_nodes: HashMap<(String, String), (FieldDef, Vec<XmlNode<'d>>)> =
        HashMap::new();
    collect_fields(recs, arch, model, &mut field_nodes).await?;

    let all_fields: Vec<FieldDef> = field_nodes.values().map(|(field, _)| field.clone()).collect();
    for ((model_name, _field_name), (field, nodes)) in field_nodes {
        // if field should trigger an onchange, add on_change="1" on the
        // nodes referring to field
        let field_model = recs.env().model(&model_name);
        let others: Vec<&FieldDef> = all_fields.iter().collect();
        if field_model.has_onchange(&field, &others)? {
            for node in nodes {
                if node.get("on_change").is_none() {
                    node.set("on_change", "1");
                }
            }
        }
    }
    Ok(())
}

/// The recursive `collect(node, model)` closure of `_postprocess_on_change`
/// (ir_ui_view.py:1618).
async fn collect_fields<'d>(
    recs: &Records,
    node: XmlNode<'d>,
    model: &Records,
    field_nodes: &mut HashMap<(String, String), (FieldDef, Vec<XmlNode<'d>>)>,
) -> OdooResult<()> {
    let mut child_model = model.clone();
    if node.tag().as_deref() == Some("field") {
        if let Some(name) = node.get("name") {
            // field = model._fields.get(node.get('name'))
            if let Ok(field) = model.class().get_field(name) {
                let key = (model.model_name().to_string(), name.to_string());
                field_nodes.entry(key).or_insert_with(|| (field.clone(), Vec::new())).1.push(node);
                // if field.relational: model = self.env[field.comodel_name]
                if field.ty.is_relational() {
                    child_model = recs.env().model(field.comodel().unwrap_or_default());
                }
            }
        }
    }
    for child in node.element_children() {
        Box::pin(collect_fields(recs, child, &child_model, field_nodes)).await?;
    }
    Ok(())
}

/// `_get_x2many_missing_view_archs(field, field_node, node_info)`
/// (ir_ui_view.py:1639): for x2many fields that require a multi-record arch
/// (kanban or list) to display the records, fetch all the archs that are
/// needed. Python returns `(arch, view)` pairs — the port cannot carry the
/// lxml archs through the calling convention yet, hence the `todo!`.
pub async fn _get_x2many_missing_view_archs<'d>(
    recs: &Records,
    field: &FieldDef,
    field_node: XmlNode<'d>,
    node_info: &NodeInfo<'d>,
) -> OdooResult<Vec<XmlNode<'d>>> {
    // current_view_types = [el.tag for el in field_node.xpath("./*[descendant::field]")]
    let current_view_types: Vec<String> =
        odoo_tools::xml_utils::xpath::xpath_elements(field_node, "./*[descendant::field]", &[])?
            .iter()
            .filter_map(|node| node.tag())
            .collect();
    let mut missing_view_types: Vec<String> = Vec::new();
    let mode = field_node.get("mode").unwrap_or("kanban,list");
    let wanted: Vec<&str> = mode.split(',').collect();
    if !wanted.iter().any(|view_type| current_view_types.contains(&view_type.to_string())) {
        let default_mode = if node_info.mobile { "kanban" } else { "list" };
        let mode = field_node.get("mode").unwrap_or(default_mode);
        missing_view_types.push(mode.split(',').next().unwrap_or_default().to_string());
    }

    if missing_view_types.is_empty() {
        return Ok(Vec::new());
    }

    let comodel = recs.model(field.comodel().unwrap_or_default()).sudo(false);
    // refs = self._get_view_refs(field_node)
    let refs = super::view_refs(&field_node);
    // Do not propagate <view_type>_view_ref of parent call to `_get_view`
    let mut context = Object::new();
    for view_type in &missing_view_types {
        let key = format!("{view_type}_view_ref");
        let value = refs
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, value)| Value::from(value.clone()))
            .unwrap_or(null);
        context.insert(key, value);
    }
    let comodel = comodel.with_context(context);
    let _ = comodel;

    // return [comodel._get_view(view_type=view_type) for view_type in missing_view_types]
    todo!(
        "TODO(port): ir_ui_view.py:1663 uses Base._get_view returning (lxml arch, view) — \
         not expressible as Ret (unit base-ir-ui-view-base)"
    );
}

/// `_postprocess_attributes(node, name_manager, node_info)`
/// (ir_ui_view.py:1665).
pub async fn _postprocess_attributes<'d>(
    recs: &Records,
    node: XmlNode<'d>,
    _node_info: &NodeInfo<'d>,
) -> OdooResult<()> {
    let _ = recs;
    // get mandatory fields
    for (attr, expr) in node.attrib() {
        if VIEW_MODIFIERS.contains(&attr.as_str()) || attr.starts_with("decoration-") {
            let vnames = get_expression_field_names(&expr)?;
            let _ = vnames;
            // name_manager.must_have_fields(node, vnames, node_info, (attr, expr))
            todo!(
                "TODO(port): ir_ui_view.py:1670 uses NameManager.must_have_fields \
                 (unit base-ir-ui-view-base)"
            );
        } else if attr == "groups" {
            node.remove_attribute("groups");
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Specific node postprocessors (ir_ui_view.py:1674-1798)
// ---------------------------------------------------------------------------

/// `_postprocess_tag_calendar(node, name_manager, node_info)`
/// (ir_ui_view.py:1677). The body only feeds the NameManager.
pub async fn _postprocess_tag_calendar<'d>(
    recs: &Records,
    node: XmlNode<'d>,
    _node_info: &NodeInfo<'d>,
) -> OdooResult<()> {
    let _ = (recs, node);
    todo!(
        "TODO(port): ir_ui_view.py:1679 uses NameManager.has_field (unit base-ir-ui-view-base)"
    );
}

/// `_postprocess_tag_field(node, name_manager, node_info)`
/// (ir_ui_view.py:1687).
pub async fn _postprocess_tag_field<'d>(
    recs: &Records,
    model: &Records,
    node: XmlNode<'d>,
    node_info: &mut NodeInfo<'d>,
) -> OdooResult<()> {
    let Some(name) = node.get("name") else { return Ok(()) };
    // attrs = {'id': node.get('id'), 'select': node.get('select')} — None
    // stays None, like Python.
    let attrs = vals! {
        "id": node.get("id").map(Value::from).unwrap_or(null),
        "select": node.get("select").map(Value::from).unwrap_or(null),
    };
    let field = model.class().field(name);

    if let Some(field) = field {
        if field.groups.is_some() {
            // group_definitions = self.env['res.groups']._get_group_definitions()
            // node_info['model_groups'] &= group_definitions.parse(field.groups, ...)
            todo!(
                "TODO(port): ir_ui_view.py:1697 uses res.groups._get_group_definitions \
                 returning SetDefinitions — not expressible as Ret (unit base-access)"
            );
        }
        let x2many_in_form = node_info.view_type == "form"
            && matches!(field.ty, FieldType::One2many | FieldType::Many2many)
            && node.get("widget").is_none()
            && !matches!(node.get("invisible"), Some("1") | Some("True"));
        if x2many_in_form {
            // Python also requires `not name_manager.parent` before embedding
            // the missing x2many archs (unit base-ir-ui-view-base).
            todo!(
                "TODO(port): ir_ui_view.py:1704 needs NameManager.parent and \
                 _get_x2many_missing_view_archs (unit base-ir-ui-view-base)"
            );
        }

        if field.ty.is_relational() {
            // domain = node.get('domain') or node_info['editable'] and
            //          field._description_domain(self.env)
            let domain: Option<Value> = match node.get("domain").filter(|domain| !domain.is_empty())
            {
                Some(domain) => Some(v!(domain)),
                None => {
                    if node_info.editable {
                        Some(odoo_orm::fields_relational::description_domain(field, recs.env()).await?)
                    } else {
                        None
                    }
                }
            };
            if let Some(domain) = domain.filter(|domain| domain.as_str().is_some()) {
                let domain = domain.as_str().unwrap_or_default().to_string();
                let vnames = get_expression_field_names(&domain)?;
                let _ = vnames;
                // name_manager.must_have_fields(node, vnames, node_info, ('domain', domain))
                todo!(
                    "TODO(port): ir_ui_view.py:1720 uses NameManager.must_have_fields \
                     (unit base-ir-ui-view-base)"
                );
            }
        }
        if field.ty == FieldType::Properties
            && odoo_orm::fields_properties::definition_record(field).is_some()
        {
            let _ = odoo_orm::fields_properties::definition_record(field);
            // name_manager.must_have_fields(node, [field.definition_record], node_info,
            //                               ('fieldname', field.name))
            todo!(
                "TODO(port): ir_ui_view.py:1722 uses NameManager.must_have_fields \
                 (unit base-ir-ui-view-base)"
            );
        }
        if let Some(context) = node.get("context").filter(|context| !context.is_empty()) {
            let vnames = get_expression_field_names(context)?;
            let _ = vnames;
            // name_manager.must_have_fields(node, vnames, node_info, ('context', context))
            todo!(
                "TODO(port): ir_ui_view.py:1726 uses NameManager.must_have_fields \
                 (unit base-ir-ui-view-base)"
            );
        }
        if field.ty == FieldType::Binary {
            if let Some(field_filename) = node.get("filename").filter(|name| !name.is_empty()) {
                let _ = field_filename;
                // name_manager.must_have_fields(node, [field_filename], node_info,
                //                               ("filename", field_filename))
                todo!(
                    "TODO(port): ir_ui_view.py:1728 uses NameManager.must_have_fields \
                     (unit base-ir-ui-view-base)"
                );
            }
        }

        for child in node.element_children() {
            if matches!(
                child.tag().as_deref(),
                Some("form" | "list" | "graph" | "kanban" | "calendar")
            ) {
                node_info.children = Some(Vec::new());
                let comodel_name = field.comodel().unwrap_or_default();
                Box::pin(_postprocess_view(
                    recs,
                    child,
                    comodel_name,
                    node_info.editable,
                    Some(&*node_info),
                    &Object::new(),
                ))
                .await?;
            }
        }

        if node_info.editable && matches!(field.ty, FieldType::Many2one | FieldType::Many2many) {
            node.set("model_access_rights", field.comodel().unwrap_or_default());
        }
    }

    let _ = (attrs, name);
    // name_manager.has_field(node, name, node_info, attrs)
    todo!("TODO(port): ir_ui_view.py:1738 uses NameManager.has_field (unit base-ir-ui-view-base)");
}

/// `_postprocess_tag_form(node, name_manager, node_info)` (ir_ui_view.py:1740).
pub async fn _postprocess_tag_form<'d>(
    recs: &Records,
    model: &Records,
    node: XmlNode<'d>,
) -> OdooResult<()> {
    let _ = recs;
    // result = name_manager.model.view_header_get(False, node.tag)
    let tag = node.tag().unwrap_or_default();
    let result = model
        .call("view_header_get", &[v!(false), v!(tag)], &Object::new())
        .await?;
    let Ret::Value(result) = result else {
        return Err(OdooError::internal("view_header_get did not return a value"));
    };
    if result.is_truthy() {
        node.set("string", &result.to_string());
    }
    Ok(())
}

/// `_postprocess_tag_groupby(node, name_manager, node_info)`
/// (ir_ui_view.py:1745): groupby nodes are processed as nested views because
/// they may contain fields on the comodel.
pub async fn _postprocess_tag_groupby<'d>(
    recs: &Records,
    model: &Records,
    node: XmlNode<'d>,
    node_info: &mut NodeInfo<'d>,
) -> OdooResult<()> {
    let Some(name) = node.get("name") else { return Ok(()) };
    let field = model.class().field(name);
    let Some(field) = field.filter(|field| field.ty.is_relational()) else {
        return Ok(());
    };
    // post-process the node as a nested view, and associate it to the field
    node_info.children = Some(Vec::new());
    let comodel_name = field.comodel().unwrap_or_default();
    Box::pin(_postprocess_view(recs, node, comodel_name, false, Some(&*node_info), &Object::new()))
        .await?;
    // name_manager.has_field(node, name, node_info)
    todo!("TODO(port): ir_ui_view.py:1755 uses NameManager.has_field (unit base-ir-ui-view-base)");
}

/// `_postprocess_tag_card(node, name_manager, node_info)` (ir_ui_view.py:1757):
/// card nodes are processed as nested sub-views on the same model so that
/// fields auto-added for expression evaluation land inside <card>.
pub async fn _postprocess_tag_card<'d>(
    recs: &Records,
    model: &Records,
    node: XmlNode<'d>,
    node_info: &mut NodeInfo<'d>,
) -> OdooResult<()> {
    // When this is called as the root of the recursive sub-view call below,
    // view_type is 'card' and children should be processed normally by the
    // inner stack — returning here lets that happen without re-entering.
    if node_info.view_type == "card" {
        return Ok(());
    }
    node_info.children = Some(Vec::new());
    Box::pin(_postprocess_view(
        recs,
        node,
        model.model_name(),
        false,
        Some(&*node_info),
        &Object::new(),
    ))
    .await?;
    Ok(())
}

/// `_postprocess_tag_label(node, name_manager, node_info)` (ir_ui_view.py:1769).
pub async fn _postprocess_tag_label<'d>(
    recs: &Records,
    model: &Records,
    node: XmlNode<'d>,
    _node_info: &mut NodeInfo<'d>,
) -> OdooResult<()> {
    let Some(for_) = node.get("for").filter(|for_| !for_.is_empty()) else {
        return Ok(());
    };
    let field = model.class().field(for_);
    if let Some(field) = field.filter(|field| field.groups.is_some()) {
        let _ = (recs, field);
        // group_definitions = self.env['res.groups']._get_group_definitions()
        // node_info['model_groups'] &= group_definitions.parse(field.groups, ...)
        todo!(
            "TODO(port): ir_ui_view.py:1774 uses res.groups._get_group_definitions \
             returning SetDefinitions — not expressible as Ret (unit base-access)"
        );
    }
    Ok(())
}

/// `_postprocess_tag_filter(node, name_manager, node_info)` (ir_ui_view.py:1777).
pub async fn _postprocess_tag_filter<'d>(
    recs: &Records,
    model: &Records,
    node: XmlNode<'d>,
    _node_info: &mut NodeInfo<'d>,
) -> OdooResult<()> {
    for attribute in ["date", "end_date"] {
        let field = model.class().field(node.get(attribute).unwrap_or_default());
        if let Some(field) = field.filter(|field| field.groups.is_some()) {
            let _ = (recs, field);
            // group_definitions = self.env['res.groups']._get_group_definitions()
            // node_info['model_groups'] &= group_definitions.parse(field.groups, ...)
            todo!(
                "TODO(port): ir_ui_view.py:1781 uses res.groups._get_group_definitions \
                 returning SetDefinitions — not expressible as Ret (unit base-access)"
            );
        }
    }
    Ok(())
}

/// `_postprocess_tag_search(node, name_manager, node_info)` (ir_ui_view.py:1784):
/// the searchpanel child is a nested view on the same model.
pub async fn _postprocess_tag_search<'d>(
    recs: &Records,
    model: &Records,
    node: XmlNode<'d>,
    node_info: &mut NodeInfo<'d>,
) -> OdooResult<()> {
    let searchpanel: Vec<XmlNode<'d>> = node
        .element_children()
        .into_iter()
        .filter(|child| child.tag().as_deref() == Some("searchpanel"))
        .collect();
    if let Some(first) = searchpanel.first() {
        Box::pin(_postprocess_view(
            recs,
            *first,
            model.model_name(),
            false,
            Some(&*node_info),
            &Object::new(),
        ))
        .await?;
        node_info.children = Some(
            node.element_children()
                .into_iter()
                .filter(|child| child.tag().as_deref() != Some("searchpanel"))
                .collect(),
        );
    }
    Ok(())
}

/// `_postprocess_tag_kanban(node, name_manager, node_info)` (ir_ui_view.py:1790):
/// inline the card view if the kanban node references one via `card_id`.
pub async fn _postprocess_tag_kanban<'d>(
    recs: &Records,
    node: XmlNode<'d>,
    _node_info: &mut NodeInfo<'d>,
) -> OdooResult<()> {
    if let Some(card_id) = node.get("card_id").filter(|card_id| !card_id.is_empty()) {
        // card_arch, _card_view = self._get_view(view_id=int(card_id), view_type='card')
        let card_id: i64 = card_id.parse().map_err(|_| {
            OdooError::internal(format!("invalid literal for int() with base 10: '{card_id}'"))
        })?;
        let _ = (recs, card_id);
        todo!(
            "TODO(port): ir_ui_view.py:1793 uses Base._get_view returning (lxml arch, view) — \
             not expressible as Ret (unit base-ir-ui-view-base)"
        );
    }
    Ok(())
}

/// `_postprocess_tag_list(node, name_manager, node_info)` (ir_ui_view.py:1796):
/// reuse the form view post-processing.
pub async fn _postprocess_tag_list<'d>(
    recs: &Records,
    model: &Records,
    node: XmlNode<'d>,
) -> OdooResult<()> {
    _postprocess_tag_form(recs, model, node).await
}

// ---------------------------------------------------------------------------
// view editability (ir_ui_view.py:1800-1840)
// ---------------------------------------------------------------------------

/// `_editable_node(node, name_manager)` (ir_ui_view.py:1804): whether the
/// given node must be considered editable.
pub async fn _editable_node(
    recs: &Records,
    model: &Records,
    node: XmlNode<'_>,
) -> OdooResult<bool> {
    match node.tag().as_deref() {
        Some("form") => return Ok(_editable_tag_form()),
        Some("list") => return Ok(_editable_tag_list(node)),
        Some("field") => return _editable_tag_field(model, node).await,
        _ => {}
    }
    // by default views are non-editable:
    // `node.tag not in (item[0] for item in self._fields['type'].selection)`
    let type_field = recs.class().field("type").ok_or_else(|| {
        OdooError::internal("the view model has no field 'type'")
    })?;
    let view_types = selection_values(type_field)?;
    Ok(!view_types.contains(&node.tag().unwrap_or_default()))
}

/// `_editable_tag_form(node, name_manager)` (ir_ui_view.py:1812).
pub fn _editable_tag_form() -> bool {
    true
}

/// `_editable_tag_list(node, name_manager)` (ir_ui_view.py:1815).
pub fn _editable_tag_list(node: XmlNode<'_>) -> bool {
    // node.get('editable') or node.get('multi_edit') — an empty string is
    // falsy like in Python.
    let truthy = |value: Option<&str>| value.map(|value| !value.is_empty()).unwrap_or(false);
    truthy(node.get("editable")) || truthy(node.get("multi_edit"))
}

/// `_editable_tag_field(node, name_manager)` (ir_ui_view.py:1818).
pub async fn _editable_tag_field(model: &Records, node: XmlNode<'_>) -> OdooResult<bool> {
    let name = node.get("name").unwrap_or_default();
    let field = model.class().field(name);
    // field is None or field.is_editable() and node.get('readonly') not in ('1', 'True')
    Ok(match field {
        None => true,
        Some(field) => {
            is_editable(field) && !matches!(node.get("readonly"), Some("1") | Some("True"))
        }
    })
}

/// `Field.is_editable()` (orm/fields.py:1112): whether the field can be
/// editable in a view (`not readonly`).
fn is_editable(field: &FieldDef) -> bool {
    !field.readonly.unwrap_or(false)
}

/// The view type names of the `type` selection field — the first items of the
/// selection (the Python iterates `self._fields['type'].selection`).
fn selection_values(field: &FieldDef) -> OdooResult<Vec<String>> {
    let FieldArgs::Selection { selection: Some(SelectionSpec::Static(selection)), .. } = &field.args
    else {
        todo!(
            "TODO(port): ir_ui_view.py:1810 reads the selection of the 'type' field: only \
             static selections are supported"
        );
    };
    Ok(selection.iter().map(|(value, _label)| value.clone()).collect())
}

/// `_onchange_able_view(node)` (ir_ui_view.py:1822). Python returns None for
/// unknown tags, which is falsy; the port returns false.
pub fn _onchange_able_view(node: XmlNode<'_>) -> bool {
    match node.tag().as_deref() {
        Some("form") | Some("list") | Some("kanban") => true,
        _ => false,
    }
}

/// `_modifiers_from_model(node)` (ir_ui_view.py:1836).
pub fn _modifiers_from_model(node: XmlNode<'_>) -> Vec<&'static str> {
    let mut modifier_names = Vec::new();
    if matches!(node.tag().as_deref(), Some("kanban" | "list" | "form")) {
        modifier_names.extend(["readonly", "required"]);
    }
    modifier_names
}

/// Dispatch a `_postprocess_tag_*` call — the Rust stand-in for Python's
/// `getattr(self, f"_postprocess_tag_{tag}", None)` (ir_ui_view.py:1516).
/// Returns `Ok(true)` when a postprocessor ran, `Ok(false)` when the tag has
/// none.
pub(crate) async fn dispatch_postprocess_tag<'d>(
    recs: &Records,
    model: &Records,
    node: XmlNode<'d>,
    node_info: &mut NodeInfo<'d>,
) -> OdooResult<bool> {
    let tag = node.tag().unwrap_or_default();
    match tag.as_str() {
        "calendar" => _postprocess_tag_calendar(recs, node, node_info).await?,
        "field" => _postprocess_tag_field(recs, model, node, node_info).await?,
        "form" => _postprocess_tag_form(recs, model, node).await?,
        "groupby" => _postprocess_tag_groupby(recs, model, node, node_info).await?,
        "card" => _postprocess_tag_card(recs, model, node, node_info).await?,
        "label" => _postprocess_tag_label(recs, model, node, node_info).await?,
        "filter" => _postprocess_tag_filter(recs, model, node, node_info).await?,
        "search" => _postprocess_tag_search(recs, model, node, node_info).await?,
        "kanban" => _postprocess_tag_kanban(recs, node, node_info).await?,
        "list" => _postprocess_tag_list(recs, model, node).await?,
        _ => return Ok(false),
    }
    Ok(true)
}
