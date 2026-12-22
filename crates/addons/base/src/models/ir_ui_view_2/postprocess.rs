//! Port of `odoo/addons/base/models/ir_ui_view.py` lines 1460-1840
//! (unit base-ir-ui-view-2): the view postprocessing of the second part of
//! `IrUiView` â€" `_postprocess_view`, the per-tag postprocessors and the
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
/// architecture's NameManager; the port does too.
pub async fn _postprocess_view<'d>(
    recs: &Records,
    node: XmlNode<'d>,
    model_name: &str,
    editable: bool,
    node_info: Option<&NodeInfo<'d>>,
    options: &Object,
) -> OdooResult<crate::models::ir_ui_view_base::NameManager> {
    use crate::models::ir_ui_view_base::NameManager;
    use odoo_tools::set_expression::universal_union;

    let root = node;

    // if model_name not in self.env: self._raise_view_error(...)
    if !recs.env().contains_model(model_name) {
        return Err(view_error(recs, format!("Model not found: {model_name}"), Some(&root))
            .await
            .expect_err("_raise_view_error raises"));
    }
    let model = recs.env().model(model_name);

    let group_definitions = super::group_definitions(recs).await?;

    // model_groups/view_groups: access groups for the model/view
    let mut model_groups = match node_info {
        Some(node_info) => node_info.model_groups.clone(),
        None => group_definitions.universe(),
    };
    let view_groups = match node_info {
        Some(node_info) => node_info.view_groups.clone(),
        None => universal_union(),
    };
    let parent_name_manager = node_info.and_then(|node_info| node_info.name_manager.clone());

    // combine model access groups with this model's access groups
    let access_groups = _get_access_groups(recs, &group_definitions, model_name).await?;
    model_groups = model_groups.intersection(&access_groups);

    let name_manager =
        NameManager::new(&model, parent_name_manager.as_ref(), model_groups.clone()).await?;

    let root_info = NodeInfo {
        view_type: root.tag().unwrap_or_default(),
        editable: editable && _editable_node(recs, &model, root).await?,
        validate: false,
        mobile: options.get("mobile").map(Value::is_truthy).unwrap_or(false),
        model_groups: model_groups.clone(),
        view_groups: view_groups.clone(),
        name_manager: Some(name_manager.clone()),
        children: None,
    };

    let is_compute_warning_info =
        options.get("is_compute_warning_info").map(Value::is_truthy).unwrap_or(false);

    // self._postprocess_debug_to_cache(root) â€" the free function of unit
    // base-ir-ui-view (ir_ui_view.py:1423), node form
    crate::models::ir_ui_view::postprocess::postprocess_debug_to_cache_node(&root)?;

    // use a stack to recursively traverse the tree
    let mut stack = vec![(root, view_groups, editable)];
    while let Some((node, view_groups, editable)) = stack.pop() {
        // compute default
        let had_parent = node.getparent().is_some();
        let mut node_info = NodeInfo {
            view_type: root_info.view_type.clone(),
            editable: editable && _editable_node(recs, &model, node).await?,
            validate: false,
            mobile: root_info.mobile,
            model_groups: root_info.model_groups.clone(),
            view_groups: view_groups.clone(),
            name_manager: Some(name_manager.clone()),
            children: None,
        };

        let node_groups = node.get("groups").map(str::to_string).filter(|groups| !groups.is_empty());
        if let Some(node_groups) = &node_groups {
            node_info.view_groups =
                node_info.view_groups.intersection(&group_definitions.parse(node_groups, false)?);
        }

        // tag-specific postprocessing
        dispatch_postprocess_tag(recs, &model, node, &name_manager, &mut node_info).await?;
        if had_parent && node.getparent().is_none() {
            // the node has been removed, stop processing here
            continue;
        }

        // if present, iterate on node_info['children'] instead of node
        let children = match &node_info.children {
            Some(children) => children.clone(),
            None => node.element_children(),
        };
        for child in children.into_iter().rev() {
            stack.push((child, node_info.view_groups.clone(), node_info.editable));
        }

        if node_groups.is_some() || root_info.model_groups != node_info.model_groups {
            let groups = node_info.model_groups.intersection(&node_info.view_groups);
            node.set("__groups_key__", groups.key());
        }

        _postprocess_attributes(recs, node, &name_manager, &node_info).await?;

        if let Some(node_groups) = &node_groups {
            if is_compute_warning_info {
                // reset the groups attributes to display in log
                node.set("groups", node_groups);
            }
        }
    }

    let missing_fields = _add_missing_fields(recs, root, &name_manager).await?;

    if is_compute_warning_info {
        // Python accumulates into `self.warning_info` (the Html field of the
        // view); the port reads it, appends, writes it back.
        let mut warning_info = field_or_null_value(recs, "warning_info").await;
        for (name, (missing_groups, reasons)) in &missing_fields {
            let Some((error_message, _kind)) = name_manager
                ._error_message_group_inconsistency(name, missing_groups.clone(), reasons)
                .await?
            else {
                continue;
            };
            if !error_message.is_empty() {
                if warning_info.is_truthy() {
                    warning_info = v!(format!("{}<br/>\n<br/>", warning_info.to_string()));
                }
                warning_info =
                    v!(format!("{}{}", warning_info.to_string(), error_message.replace('\n', "<br/>\n")));
            }
        }
        recs.set("warning_info", warning_info).await?;
    }

    name_manager.update_available_fields().await?;

    root.set("model_access_rights", model_name);

    if _onchange_able_view(root) {
        _postprocess_on_change(recs, root, &model).await?;
    }

    Ok(name_manager)
}

/// `recs.warning_info` (or `''` when the view model carries no such field,
/// e.g. the fixtures).
async fn field_or_null_value(recs: &Records, fname: &str) -> Value {
    recs.get(fname).await.unwrap_or_else(|_| Value::Str(String::new()))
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
    // return group_definitions.from_ids(groups._ids) â€" keep_subsets=True
    let ids = groups.int_ids()?;
    group_definitions.from_ids(&ids, true)
}

/// `_add_missing_fields(node, name_manager)` (ir_ui_view.py:1563): add the
/// fields required for evaluating expressions in the view given by ``node``.
pub async fn _add_missing_fields<'d>(
    _recs: &Records,
    node: XmlNode<'d>,
    name_manager: &crate::models::ir_ui_view_base::NameManager,
) -> OdooResult<Vec<(String, (Option<odoo_tools::set_expression::Union>, Vec<crate::models::ir_ui_view_base::name_manager::UsedField>))>> {
    use crate::models::ir_ui_view_base::name_manager::UsedField;
    let root = node;
    let missing_fields = name_manager.get_missing_fields().await?;
    let field_info = name_manager.field_info().await?;
    for (name, (missing_groups, reasons)) in &missing_fields {
        if !field_info.contains_key(name.as_str()) {
            continue;
        }

        // If the available fields have different groups then to avoid it being
        // missing for certain users, we virtually add a field with common
        // groups.
        name_manager.field_entry_set_default_info(name);
        if let Some(missing_groups) = missing_groups {
            name_manager.field_entry_append_groups(name, missing_groups.clone());
        }
        name_manager.add_available_name(name);

        // readonly = True; if a filename use carries a readonly attribute it
        // wins (kept as the string, like Python), else a binary field falls
        // back on its own readonly flag.
        let mut readonly = "True".to_string();
        let filename_reasons: Vec<&UsedField> = reasons
            .iter()
            .filter(|reason| {
                matches!(&reason.use_, Value::Tuple(parts) if parts.first().is_some_and(|first| first.as_str() == Some("filename")))
            })
            .collect();
        if let Some(reason) = filename_reasons.last() {
            // node = filename_reasons[-1][2]
            let node = &reason.node;
            if let Some(node_readonly) = node.get("readonly").filter(|value| !value.is_empty()) {
                readonly = node_readonly.to_string();
            } else {
                let fname = node.get("name").unwrap_or_default();
                let field_model = name_manager.model();
                let field = field_model.class().field(fname);
                if let Some(field) = field {
                    // if field.type == "binary": readonly = field.readonly or False
                    if field.ty == odoo_orm::fields::FieldType::Binary {
                        readonly = if field.readonly.unwrap_or(false) { "True".into() } else { "False".into() };
                    }
                }
            }
        }
        // If the field is not in the view without any group restriction, add
        // the field node with all mandatory groups (or without group if the
        // mandatory field does not have groups).
        let used_by = reasons
            .iter()
            .map(|reason| {
                format!(
                    "{} ({},{})",
                    use_repr(&reason.use_),
                    reason.node.tag,
                    reason.node.get("name").unwrap_or(""),
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        let mut attrs = vals! {
            "name": name,
            "readonly": readonly,
            "data-used-by": used_by,
        };
        // 'invisible' if root.tag != 'list' else 'column_invisible': 'True'
        let invisible_key =
            if root.tag().as_deref() != Some("list") { "invisible" } else { "column_invisible" };
        attrs.insert(invisible_key.into(), v!("True"));

        if let Some(missing_groups) = missing_groups {
            // subset_groups = missing_groups.invert_intersect(name_manager.model_groups)
            let mut subset_groups = missing_groups.invert_intersect(&name_manager.model_groups());
            if subset_groups.is_none() {
                subset_groups = Some(missing_groups.clone());
            }
            if let Some(subset_groups) = subset_groups {
                if !subset_groups.is_universal() {
                    attrs.insert("__groups_key__".into(), v!(subset_groups.key()));
                }
            }
        }

        let tree = odoo_tools::xml_utils::tree::XmlTree::new();
        let item = tree.create_element("field");
        for (key, value) in &attrs {
            item.set(key, &value.to_string());
        }
        item.set_tail(Some("\n"));
        root.append(item);
    }
    Ok(missing_fields)
}

/// `' '.join(f"{attr}={expr!r} (...)")` â€" the `use` description of a
/// `data-used-by` attribute: strings as-is, tuples in their `repr` shape.
fn use_repr(use_: &Value) -> String {
    match use_ {
        Value::Tuple(parts) => {
            let attr = parts.first().map(Value::to_string).unwrap_or_default();
            let expr = parts.get(1).map(|expr| expr.py_repr()).unwrap_or_default();
            format!("{attr}={expr}")
        }
        other => other.py_repr(),
    }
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
/// needed. Python returns `(arch, view)` pairs; the port returns the archs as
/// parsed trees (only the archs are used by the callers), the `comodel
/// ._get_view(view_type=...)` being the default view of the type with its
/// combined arch.
pub async fn _get_x2many_missing_view_archs<'d>(
    recs: &Records,
    field: &FieldDef,
    field_node: XmlNode<'d>,
    node_info: &NodeInfo<'d>,
) -> OdooResult<Vec<odoo_tools::xml_utils::tree::XmlTree>> {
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

    // return [comodel._get_view(view_type=view_type) for view_type in missing_view_types]
    let mut archs = Vec::with_capacity(missing_view_types.len());
    for view_type in &missing_view_types {
        // _get_view(view_type=...): default_view(view_type), then the
        // combined arch of that view (unit base-ir-ui-view)
        let default = comodel.call("default_view", &[v!(view_type)], &Object::new()).await?;
        let view = match default {
            Ret::Records(records) if !records.is_empty() => records,
            Ret::Records(_) => {
                return Err(OdooError::user(format!(
                    "No default view of type '{}' found for model '{}'",
                    view_type,
                    comodel.model_name(),
                )));
            }
            Ret::Value(value) if value.is_truthy() => match value.to_i64() {
                Some(id) => comodel.browse(vec![Id::Db(id)]),
                None => {
                    return Err(OdooError::internal("default_view() did not return a view id"));
                }
            },
            Ret::Value(_) => {
                return Err(OdooError::user(format!(
                    "No default view of type '{}' found for model '{}'",
                    view_type,
                    comodel.model_name(),
                )));
            }
            _ => return Err(OdooError::internal("default_view() did not return a view id")),
        };
        let arch = crate::models::ir_ui_view::inherit::get_combined_arch_string(&view).await?;
        archs.push(odoo_tools::xml_utils::tree::XmlTree::parse_str(&arch)?);
    }
    Ok(archs)
}

/// `_postprocess_attributes(node, name_manager, node_info)`
/// (ir_ui_view.py:1665).
pub async fn _postprocess_attributes<'d>(
    recs: &Records,
    node: XmlNode<'d>,
    name_manager: &crate::models::ir_ui_view_base::NameManager,
    node_info: &NodeInfo<'d>,
) -> OdooResult<()> {
    let _ = recs;
    // get mandatory fields
    for (attr, expr) in node.attrib() {
        if VIEW_MODIFIERS.contains(&attr.as_str()) || attr.starts_with("decoration-") {
            let vnames: Vec<String> =
                get_expression_field_names(&expr)?.into_iter().collect();
            // name_manager.must_have_fields(node, vnames, node_info, (attr, expr))
            let snapshot = crate::models::ir_ui_view_base::NodeRef::from_node(&node)?;
            name_manager.must_have_fields(
                &snapshot,
                &vnames,
                &super::nm_node_info(node_info),
                v!((attr.as_str(), expr.as_str())),
            )?;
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
/// (ir_ui_view.py:1677).
pub async fn _postprocess_tag_calendar<'d>(
    _recs: &Records,
    node: XmlNode<'d>,
    node_info: &NodeInfo<'d>,
) -> OdooResult<()> {
    let name_manager = super::nm_of(node_info)?;
    let snapshot = super::node_ref(&node)?;
    for additional_field in ["date_start", "date_stop", "color", "all_day"] {
        if let Some(fname) = node.get(additional_field).filter(|fname| !fname.is_empty()) {
            name_manager.has_field(&snapshot, fname, &super::nm_node_info(node_info), None);
        }
    }
    if let Some(fname) = node.get("aggregate").filter(|fname| !fname.is_empty()) {
        // fname.split(':')[0]
        let name = fname.split_once(':').map_or(fname, |(head, _)| head);
        name_manager.has_field(&snapshot, name, &super::nm_node_info(node_info), None);
    }
    for f in node.element_children() {
        if f.tag().as_deref() == Some("filter") {
            name_manager.has_field(
                &snapshot,
                f.get("name").unwrap_or_default(),
                &super::nm_node_info(node_info),
                None,
            );
        }
    }
    Ok(())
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
    // attrs = {'id': node.get('id'), 'select': node.get('select')} â€" None
    // stays None, like Python.
    let attrs = vals! {
        "id": node.get("id").map(Value::from).unwrap_or(null),
        "select": node.get("select").map(Value::from).unwrap_or(null),
    };
    let name_manager = super::nm_of(node_info)?;
    let field = model.class().field(name);

    if let Some(field) = field {
        if let Some(groups) = super::field_groups_xmlids(field).filter(|groups| !groups.is_empty()) {
            // node_info['model_groups'] &= group_definitions.parse(field.groups, ...)
            let definitions = super::group_definitions(recs).await?;
            node_info.model_groups =
                node_info.model_groups.intersection(&definitions.parse(groups, false)?);
        }
        let x2many_in_form = node_info.view_type == "form"
            && matches!(field.ty, FieldType::One2many | FieldType::Many2many)
            && node.get("widget").is_none()
            && !matches!(node.get("invisible"), Some("1") | Some("True"))
            && name_manager.parent().is_none();
        if x2many_in_form {
            // Embed kanban/list/form views for visible x2many fields in form
            // views if no widget or the widget requires it.
            for arch in Box::pin(_get_x2many_missing_view_archs(recs, field, node, node_info)).await?
            {
                if let Some(arch_root) = arch.root_element() {
                    node.append(arch_root);
                }
            }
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
                let vnames: Vec<String> =
                    get_expression_field_names(&domain)?.into_iter().collect();
                // must_have_fields(node, vnames, node_info, ('domain', domain))
                let snapshot = super::node_ref(&node)?;
                name_manager.must_have_fields(
                    &snapshot,
                    &vnames,
                    &super::nm_node_info(node_info),
                    v!(("domain", domain.as_str())),
                )?;
            }
        }
        if field.ty == FieldType::Properties
            && odoo_orm::fields_properties::definition_record(field).is_some()
        {
            // must_have_fields(node, [definition_record], node_info, ('fieldname', field.name))
            let definition_record =
                odoo_orm::fields_properties::definition_record(field).unwrap_or_default().to_string();
            let snapshot = super::node_ref(&node)?;
            name_manager.must_have_fields(
                &snapshot,
                &[definition_record],
                &super::nm_node_info(node_info),
                v!(("fieldname", field.name.as_str())),
            )?;
        }
        if let Some(context) = node.get("context").filter(|context| !context.is_empty()) {
            let vnames: Vec<String> =
                get_expression_field_names(context)?.into_iter().collect();
            // must_have_fields(node, vnames, node_info, ('context', context))
            let snapshot = super::node_ref(&node)?;
            name_manager.must_have_fields(
                &snapshot,
                &vnames,
                &super::nm_node_info(node_info),
                v!(["context", context]),
            )?;
        }
        if field.ty == FieldType::Binary {
            if let Some(field_filename) = node.get("filename").filter(|name| !name.is_empty()) {
                // must_have_fields(node, [field_filename], node_info, ("filename", ...))
                let snapshot = super::node_ref(&node)?;
                name_manager.must_have_fields(
                    &snapshot,
                    &[field_filename.to_string()],
                    &super::nm_node_info(node_info),
                    v!(["filename", field_filename]),
                )?;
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

    // name_manager.has_field(node, name, node_info, attrs)
    let snapshot = super::node_ref(&node)?;
    name_manager.has_field(&snapshot, name, &super::nm_node_info(node_info), Some(&attrs));
    Ok(())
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
    let name_manager = super::nm_of(node_info)?;
    name_manager.has_field(&super::node_ref(&node)?, name, &super::nm_node_info(node_info), None);
    Ok(())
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
    // inner stack â€" returning here lets that happen without re-entering.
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
    node_info: &mut NodeInfo<'d>,
) -> OdooResult<()> {
    let Some(for_) = node.get("for").filter(|for_| !for_.is_empty()) else {
        return Ok(());
    };
    let field = model.class().field(for_);
    if let Some(field) = field.filter(|field| field.groups.is_some()) {
        // node_info['model_groups'] &= group_definitions.parse(field.groups, ...)
        let groups = super::field_groups_xmlids(field).unwrap_or_default();
        let definitions = super::group_definitions(recs).await?;
        node_info.model_groups =
            node_info.model_groups.intersection(&definitions.parse(groups, false)?);
    }
    Ok(())
}

/// `_postprocess_tag_filter(node, name_manager, node_info)` (ir_ui_view.py:1777).
pub async fn _postprocess_tag_filter<'d>(
    recs: &Records,
    model: &Records,
    node: XmlNode<'d>,
    node_info: &mut NodeInfo<'d>,
) -> OdooResult<()> {
    for attribute in ["date", "end_date"] {
        let field = model.class().field(node.get(attribute).unwrap_or_default());
        if let Some(field) = field.filter(|field| field.groups.is_some()) {
            // node_info['model_groups'] &= group_definitions.parse(field.groups, ...)
            let groups = super::field_groups_xmlids(field).unwrap_or_default();
            let definitions = super::group_definitions(recs).await?;
            node_info.model_groups =
                node_info.model_groups.intersection(&definitions.parse(groups, false)?);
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
        let view = recs.browse(vec![Id::Db(card_id)]);
        let card_arch = crate::models::ir_ui_view::inherit::get_combined_arch_string(&view).await?;
        let tree = odoo_tools::xml_utils::tree::XmlTree::parse_str(&card_arch)?;
        if let Some(card_root) = tree.root_element() {
            node.append(card_root);
        }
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
    // node.get('editable') or node.get('multi_edit') â€" an empty string is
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

/// The view type names of the `type` selection field â€" the first items of the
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

/// Dispatch a `_postprocess_tag_*` call â€" the Rust stand-in for Python's
/// `getattr(self, f"_postprocess_tag_{tag}", None)` (ir_ui_view.py:1516).
/// Returns `Ok(true)` when a postprocessor ran, `Ok(false)` when the tag has
/// none.
pub(crate) async fn dispatch_postprocess_tag<'d>(
    recs: &Records,
    model: &Records,
    node: XmlNode<'d>,
    _name_manager: &crate::models::ir_ui_view_base::NameManager,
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
