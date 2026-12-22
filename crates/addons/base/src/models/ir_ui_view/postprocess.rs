//! Port of the postprocessing entry points of `IrUiView`, first part
//! (`odoo/addons/base/models/ir_ui_view.py`): `postprocess_and_fields` (L1322),
//! `_postprocess_access_rights` (L1348), `_postprocess_debug_to_cache` (L1423)
//! and `_postprocess_debug` (L1450).
//!
//! They all take an lxml element, so the logic is ported as free functions and
//! the registered forms are `todo!()` wrappers. The main engine
//! (`_postprocess_view`) is defined at line 1460 -- unit base-ir-ui-view-2.

use odoo::prelude::*;
use odoo_orm::prelude::*;
use odoo_tools::xml_utils::tree::{XmlNode, XmlTree};

odoo_orm::method! {
    /// `postprocess_and_fields(self, node, model=None, **options)`
    /// (ir_ui_view.py:1322), registered form: the Python method receives an
    /// lxml element.
    pub async fn postprocess_and_fields(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!("TODO(port): ir_ui_view.py:1322 receives an lxml element; use the free function postprocess_and_fields_xml()");
    }
}

/// `postprocess_and_fields(node, model=None, **options)` (ir_ui_view.py:1322),
/// the free-function form: return an architecture and a description of all the
/// fields. The field description combines the result of `fields_get()` and
/// `postprocess()`.
///
/// The Python method returns `(arch, models)` where `models` maps the model
/// names to their field sets, collected from the `NameManager` tree (unit
/// base-ir-ui-view-base).
pub async fn postprocess_and_fields_xml<'d>(
    recs: Option<&Records>,
    tree: &XmlTree,
    model: Option<&str>,
    options: &Object,
) -> OdooResult<(String, Object)> {
    // self and self.ensure_one() -- self is at most one view; the port needs
    // the view recordset for the model-method calls of `_postprocess_view`.
    let view = recs.ok_or_else(|| {
        OdooError::internal(
            "postprocess_and_fields needs the view recordset (self) -- the port's model calls take one",
        )
    })?;
    view.ensure_one()?;

    // name_manager = self._postprocess_view(node, model or self.model, **options)
    let node = tree
        .root_element()
        .ok_or_else(|| OdooError::internal("the arch tree has no root element"))?;
    let model_name = match model.filter(|model| !model.is_empty()) {
        Some(model) => model.to_string(),
        None => view.get("model").await?.to_string(),
    };
    let name_manager =
        crate::models::ir_ui_view_2::postprocess::_postprocess_view(
            view,
            node,
            &model_name,
            true,
            None,
            options,
        )
        .await?;

    // arch = etree.tostring(node, encoding="unicode").replace('\t', '')
    let arch = odoo_tools::xml_utils::serialize::tostring(&node)?.replace('\t', "");

    // models.setdefault(name_manager.model._name, set())
    //     .update(name_manager.available_fields); name_managers.extend(children)
    let mut models: Object = Object::new();
    let mut name_managers = vec![name_manager];
    while let Some(name_manager) = name_managers.pop() {
        let model_of_manager = name_manager.model();
        let entry = models
            .entry(model_of_manager.model_name().to_string())
            .or_insert_with(|| v!([]));
        // a Python set of the field names; kept sorted for determinism
        let mut names: Vec<String> = entry
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        for (field_name, _) in name_manager.available_fields() {
            if !names.contains(&field_name) {
                names.push(field_name);
            }
        }
        names.sort();
        *entry = Value::from_vec(names.into_iter().map(Value::from).collect::<Vec<_>>());
        name_managers.extend(name_manager.children());
    }
    Ok((arch, models))
}

odoo_orm::method! {
    /// `_postprocess_access_rights(self, tree)` (ir_ui_view.py:1348),
    /// registered form: the Python method receives an lxml element.
    pub async fn _postprocess_access_rights(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!("TODO(port): ir_ui_view.py:1348 receives an lxml element; use the free function postprocess_access_rights_xml()");
    }
}

/// `_postprocess_access_rights(tree)` (ir_ui_view.py:1348), the free-function
/// form: apply group restrictions -- elements with a `groups` attribute should
/// be removed from the view for people who are not members, and the
/// `can_create` / `can_write` / action attributes are set from the model
/// access rights (see [`postprocess_model_access_rights_xml`]).
pub async fn postprocess_access_rights_xml(recs: &Records, tree: &XmlTree) -> OdooResult<()> {
    // Python: group_definitions = self.env['res.groups']._get_group_definitions()
    // and user_group_ids = self.env.user._get_group_ids() -- both fetched before
    // the tree walk, so no XML value is held across an `.await`.
    let definitions_value = recs
        .model("res.groups")
        .call("_get_group_definitions", &[], &Object::new())
        .await?;
    let Ret::Value(definitions_value) = definitions_value else {
        return Err(OdooError::internal(
            "res.groups._get_group_definitions did not return a value",
        ));
    };
    let group_definitions =
        crate::models::res_groups::set_definitions_from_value(&definitions_value)?;
    let user_group_ids =
        match recs.env().user().call("_get_group_ids", &[], &Object::new()).await? {
            Ret::Value(ids) => ids.to_ids().unwrap_or_default(),
            _ => return Err(OdooError::internal("res.users._get_group_ids did not return ids")),
        };

    // check the read/visibility access: `//*[@__groups_key__]`
    let root = tree
        .root_element()
        .ok_or_else(|| OdooError::internal("the arch tree has no root element"))?;
    let targets = odoo_tools::xml_utils::xpath::xpath_elements(root, "//*[@__groups_key__]", &[])?;
    for node in targets {
        // `has_access(node.attrib.pop('__groups_key__'))`
        let groups_key = node.get("__groups_key__").unwrap_or_default().to_string();
        let groups = group_definitions.from_key(&groups_key)?;
        node.remove_attribute("__groups_key__");
        if !groups.matches(&user_group_ids) {
            let tail = node.tail();
            let parent = node.getparent();
            let previous = node.getprevious();
            parent.as_ref().map(|parent| parent.remove(&node));
            if let Some(tail) = tail.filter(|tail| !tail.is_empty()) {
                if let Some(previous) = previous {
                    let joined = match previous.tail() {
                        Some(existing) => format!("{existing}{tail}"),
                        None => tail,
                    };
                    previous.set_tail(Some(&joined));
                } else if let Some(parent) = parent {
                    let joined = match parent.text() {
                        Some(existing) => format!("{existing}{tail}"),
                        None => tail,
                    };
                    parent.set_text(Some(&joined));
                }
            }
        } else if node.tag().as_deref() == Some("t") && node.attrib().is_empty() {
            // Move the content of `<t groups="">` blocks out of the node and
            // remove it (keeps the structure the web client expects).
            for child in node.element_children().into_iter().rev() {
                node.addnext(child);
            }
            if let Some(parent) = node.getparent() {
                parent.remove(&node);
            }
        }
    }

    // check the create and write access
    postprocess_model_access_rights_xml(recs, &root).await
}

/// The `@model_access_rights` half of `_postprocess_access_rights`
/// (ir_ui_view.py:1400-1419): compute and set on the node the access rights
/// based on the view type.
///
/// The access flags are fetched first (one `await` per model), then applied in
/// a synchronous pass, so that no XML value is held across an `.await`.
pub async fn postprocess_model_access_rights_xml(recs: &Records, node: &XmlNode<'_>) -> OdooResult<()> {
    // first pass (synchronous): the models whose access flags are needed
    let mut models: std::collections::HashMap<String, Option<String>> = std::collections::HashMap::new();
    for target in odoo_tools::xml_utils::xpath::xpath_elements(*node, "//*[@model_access_rights]", &[])? {
        let model_name = target.get("model_access_rights").unwrap_or_default().to_string();
        let mut group_by_comodel = None;
        if target.tag().as_deref() == Some("kanban") {
            let group_by_name = target.get("default_group_by").unwrap_or_default().to_string();
            if let Some(field) = recs.class().field(&group_by_name) {
                if field.ty == odoo_orm::fields::FieldType::Many2one {
                    group_by_comodel = field.comodel().map(str::to_string);
                }
            }
        }
        models.entry(model_name).or_insert(group_by_comodel);
    }
    // fetch the access flags (the awaits happen here, no XML in scope)
    let mut access: std::collections::HashMap<String, ModelAccessFlags> = std::collections::HashMap::new();
    for (model_name, group_by_comodel) in &models {
        let model = recs.model(model_name);
        let flags = ModelAccessFlags {
            can_create: model.has_access("create").await?,
            can_write: model.has_access("write").await?,
            can_unlink: model.has_access("unlink").await?,
            group_by: match group_by_comodel {
                Some(comodel) => Some(GroupAccessFlags {
                    can_create: recs.model(comodel).has_access("create").await?,
                    can_unlink: recs.model(comodel).has_access("unlink").await?,
                    can_write: recs.model(comodel).has_access("write").await?,
                }),
                None => None,
            },
        };
        access.insert(model_name.clone(), flags);
    }
    // second pass (synchronous): apply the flags
    apply_model_access_rights(node, &access);
    Ok(())
}

/// The access flags of one model and, for kanban views, of its
/// `default_group_by` comodel.
pub struct ModelAccessFlags {
    pub can_create: bool,
    pub can_write: bool,
    pub can_unlink: bool,
    pub group_by: Option<GroupAccessFlags>,
}

pub struct GroupAccessFlags {
    pub can_create: bool,
    pub can_unlink: bool,
    pub can_write: bool,
}

/// The second pass of [`postprocess_model_access_rights_xml`] -- pure tree
/// surgery over the fetched flags.
pub fn apply_model_access_rights(node: &XmlNode<'_>, access: &std::collections::HashMap<String, ModelAccessFlags>) {
    let Ok(targets) = odoo_tools::xml_utils::xpath::xpath_elements(*node, "//*[@model_access_rights]", &[]) else {
        return;
    };
    for target in targets {
        let model_name = target.get("model_access_rights").unwrap_or_default().to_string();
        target.remove_attribute("model_access_rights");
        let Some(flags) = access.get(&model_name) else { continue };
        if target.tag().as_deref() == Some("field") {
            // Python: can_create = model.has_access('create'); can_write =
            // model.has_access('write')
            target.set("can_create", if flags.can_create { "True" } else { "False" });
            target.set("can_write", if flags.can_write { "True" } else { "False" });
        } else {
            for (action, allowed) in
                [("create", flags.can_create), ("delete", flags.can_unlink), ("edit", flags.can_write)]
            {
                if target.get(action).is_none() && !allowed {
                    target.set(action, "False");
                }
            }
            if target.tag().as_deref() == Some("kanban") {
                if let Some(group_by) = &flags.group_by {
                    for (action, allowed) in [
                        ("group_create", group_by.can_create),
                        ("group_delete", group_by.can_unlink),
                        ("group_edit", group_by.can_write),
                    ] {
                        if target.get(action).is_none() && !allowed {
                            target.set(action, "False");
                        }
                    }
                }
            }
        }
    }
}

odoo_orm::method! {
    /// `_postprocess_debug_to_cache(self, tree)` (ir_ui_view.py:1423),
    /// registered form: the Python method receives an lxml element.
    pub async fn _postprocess_debug_to_cache(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!("TODO(port): ir_ui_view.py:1423 receives an lxml element; use the free function postprocess_debug_to_cache_xml()");
    }
}

/// `_postprocess_debug_to_cache(tree)` (ir_ui_view.py:1423), the
/// free-function form: transform the attribute `groups="base.group_no_one"`
/// into a specific attribute `__debug__` to ease the special treatment of this
/// case.
///
/// This feature is temporary because the behavior will be moved and processed
/// in javascript soon. `base.group_no_one` should not be considered a security
/// group but a display feature: when the attribute `groups` contains
/// `base.group_no_one` and other groups, we want an "and" and not an "or":
///
/// ```text
/// <filter name="not_secured" string="Not Secured" ... groups="account.group_account_secured,base.group_no_one"/>
/// ```
pub fn postprocess_debug_to_cache_xml(tree: &XmlTree) -> OdooResult<()> {
    let Some(root) = tree.root_element() else {
        return Ok(());
    };
    postprocess_debug_to_cache_node(&root)
}

/// [`postprocess_debug_to_cache_xml`] over an element handle (the form the
/// `_postprocess_view` traversal of unit base-ir-ui-view-2 calls, which holds
/// the root node without its tree).
pub fn postprocess_debug_to_cache_node(root: &XmlNode<'_>) -> OdooResult<()> {
    for node in odoo_tools::xml_utils::xpath::xpath_elements(*root, "//*[@groups]", &[])? {
        let groups_attr = node.get("groups").unwrap_or_default();
        if groups_attr.contains("base.group_no_one") {
            let groups: Vec<&str> = groups_attr.split(',').collect();
            // Python: str('base.group_no_one' in groups) -- exact membership in
            // the split list
            let debug = groups.contains(&"base.group_no_one");
            node.set("__debug__", if debug { "True" } else { "False" });
            let kept: Vec<&str> = groups
                .into_iter()
                .filter(|group| !group.ends_with("base.group_no_one"))
                .collect();
            node.set("groups", &kept.join(","));
        }
    }
    Ok(())
}

odoo_orm::method! {
    /// `_postprocess_debug(self, tree)` (ir_ui_view.py:1450), registered
    /// form: the Python method receives an lxml element.
    pub async fn _postprocess_debug(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!("TODO(port): ir_ui_view.py:1450 receives an lxml element; use the free function postprocess_debug_xml()");
    }
}

/// `_postprocess_debug(tree)` (ir_ui_view.py:1450), the free-function form:
/// apply debug mode by making nodes invisible. The `has_group` call happens
/// before the tree walk, so that no XML value is held across an `.await`.
pub async fn postprocess_debug_xml(recs: &Records, tree: &XmlTree) -> OdooResult<()> {
    let is_debug = match recs.env().user().call("has_group", &[v!("base.group_no_one")], &Object::new()).await? {
        Ret::Value(value) => value.is_truthy(),
        _ => false,
    };
    let Some(root) = tree.root_element() else {
        return Ok(());
    };
    for node in odoo_tools::xml_utils::xpath::xpath_elements(root, "//*[@__debug__]", &[])? {
        let debug = node.get("__debug__") == Some("True");
        node.remove_attribute("__debug__");
        if debug != is_debug {
            node.set("invisible", "1");
            node.set("column_invisible", "1");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_postprocess_debug_to_cache_marks_no_one() {
        // the docstring example of `_postprocess_debug_to_cache`: the
        // `base.group_no_one` group is moved to `__debug__`
        let tree =
            XmlTree::parse_str("<filter name=\"not_secured\" groups=\"account.group_account_secured,base.group_no_one\"/>")
                .unwrap();
        postprocess_debug_to_cache_xml(&tree).unwrap();
        let node = tree.root_element().unwrap();
        assert_eq!(node.get("__debug__"), Some("True"));
        assert_eq!(node.get("groups"), Some("account.group_account_secured"));

        // a non-exact mention (substring of another group) sets __debug__ to
        // False but still strips the groups ending with it
        let tree = XmlTree::parse_str("<filter groups=\"xbase.group_no_one\"/>").unwrap();
        postprocess_debug_to_cache_xml(&tree).unwrap();
        let node = tree.root_element().unwrap();
        assert_eq!(node.get("__debug__"), Some("False"));
        assert_eq!(node.get("groups"), Some(""));

        // groups without base.group_no_one are untouched
        let tree = XmlTree::parse_str("<filter groups=\"base.group_user\"/>").unwrap();
        postprocess_debug_to_cache_xml(&tree).unwrap();
        let node = tree.root_element().unwrap();
        assert_eq!(node.get("__debug__"), None);
        assert_eq!(node.get("groups"), Some("base.group_user"));
    }
}
