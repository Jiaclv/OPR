//! Port of the postprocessing entry points of `IrUiView`, first part
//! (`odoo/addons/base/models/ir_ui_view.py`): `postprocess_and_fields` (L1322),
//! `_postprocess_access_rights` (L1348), `_postprocess_debug_to_cache` (L1423)
//! and `_postprocess_debug` (L1450).
//!
//! They all take an lxml element, so the logic is ported as free functions and
//! the registered forms are `todo!()` wrappers. The main engine
//! (`_postprocess_view`) is defined at line 1460 — unit base-ir-ui-view-2.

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
    _options: &Object,
) -> OdooResult<(String, Object)> {
    // self and self.ensure_one() — self is at most one view
    if let Some(recs) = recs {
        recs.ensure_one()?;
    }
    let _ = (tree, model);

    // Python: name_manager = self._postprocess_view(node, model or self.model,
    // **options) — `_postprocess_view` is defined at line 1460 (unit
    // base-ir-ui-view-2) and returns a NameManager (unit base-ir-ui-view-base).
    todo!("TODO(port): ir_ui_view.py:1337 uses IrUiView._postprocess_view (unit base-ir-ui-view-2) and NameManager (unit base-ir-ui-view-base)");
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
/// form: apply group restrictions — elements with a `groups` attribute should
/// be removed from the view for people who are not members, and the
/// `can_create` / `can_write` / action attributes are set from the model
/// access rights (see [`postprocess_model_access_rights_xml`]).
pub async fn postprocess_access_rights_xml(recs: &Records, tree: &XmlTree) -> OdooResult<()> {
    let _user_group_ids = recs.env().user().call("_get_group_ids", &[], &Object::new()).await?;
    // Python filters `//*[@__groups_key__]` in ``tree`` — the tree walk of
    // this half is carried by the todo below.
    let _ = tree;
    // Python: group_definitions = self.env['res.groups']._get_group_definitions();
    // def has_access(groups_key):
    //     groups = group_definitions.from_key(groups_key)
    //     return groups.matches(user_group_ids)
    //
    // The group-definitions object of `res.groups` (unit base-access) carries
    // the `from_key(...).matches(...)` API; a `Value` cannot carry it, so the
    // group-filtering half of the method stops here for now. The
    // `@model_access_rights` half ([`postprocess_model_access_rights_xml`]) is
    // fully ported below.
    todo!("TODO(port): ir_ui_view.py:1363 uses res.groups._get_group_definitions().from_key(...).matches(...) (unit base-access)");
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

/// The second pass of [`postprocess_model_access_rights_xml`] — pure tree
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
    for node in odoo_tools::xml_utils::xpath::xpath_elements(root, "//*[@groups]", &[])? {
        let groups_attr = node.get("groups").unwrap_or_default();
        if groups_attr.contains("base.group_no_one") {
            let groups: Vec<&str> = groups_attr.split(',').collect();
            // Python: str('base.group_no_one' in groups) — exact membership in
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
