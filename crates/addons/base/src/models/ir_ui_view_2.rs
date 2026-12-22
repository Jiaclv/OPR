//! Port of `odoo/addons/base/models/ir_ui_view.py` lines 1460-2807
//! (unit base-ir-ui-view-2): the second part of `IrUiView` -- every method
//! whose `def` lies in that range -- and `ResetViewArchWizard`.
//!
//! The first part of the file (the fields and the earlier methods) is unit
//! `base-ir-ui-view`; the `Base` abstract extension and `NameManager` are
//! unit `base-ir-ui-view-base`.
//!
//! Boundary conventions of this unit (full lists in the status file):
//! - Python dispatches the tag helpers with
//!   `getattr(self, "_postprocess_tag_" + tag)` / `_validate_tag_*`;
//!   the port dispatches them with a Rust `match`. They stay private helpers
//!   here because their Python signatures carry lxml nodes and NameManager
//!   objects, which the `Value` calling convention of the model registry
//!   cannot carry.
//! - Where Python passes `name_manager` and only uses `.model` (the model
//!   recordset), the port passes the model recordset; every other use of the
//!   NameManager is a `todo!` for unit base-ir-ui-view-base.
//! - `res.groups._get_group_definitions()` returns a `SetDefinitions`, which
//!   cannot travel through the `Value` calling convention either; the call
//!   sites are `todo!` as well.

// Most tree-walking helpers of this unit only become reachable once the
// integrator wires the `_postprocess_view` / `_validate_view` dispatch loops
// again (they are blocked on the NameManager, unit base-ir-ui-view-base);
// this keeps the unit build warning-free until then.
#![allow(dead_code)]

use std::sync::{Arc, OnceLock};

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;
use regex::Regex;

use odoo_tools::set_expression::{SetDefinitions, Union};
use odoo_tools::xml_utils::tree::XmlNode;

// The submodule files live in the `ir_ui_view_2/` directory next to this file
// (the task's layout for units longer than ~1500 lines). The explicit
// `#[path]` keeps the resolution stable whether this file is loaded from the
// addon crate or from the unit scratch crate via `#[path]`.
#[path = "ir_ui_view_2/branding.rs"]
mod branding;
#[path = "ir_ui_view_2/postprocess.rs"]
pub(crate) mod postprocess;
#[path = "ir_ui_view_2/validation.rs"]
pub(crate) mod validation;
#[path = "ir_ui_view_2/wizard.rs"]
mod wizard;

#[cfg(test)]
#[path = "ir_ui_view_2/testutil.rs"]
mod testutil;

// ---------------------------------------------------------------------------
// File-level constants and helpers shared by the methods of this unit
// ---------------------------------------------------------------------------

/// `MOVABLE_BRANDING` (ir_ui_view.py:33): the branding attributes that view
/// inheritance distributes. The constant is defined in the file header owned
/// by unit base-ir-ui-view; duplicated here for the branding code of this
/// unit (the integrator may hoist a single copy).
pub const MOVABLE_BRANDING: [&str; 5] =
    ["data-oe-model", "data-oe-id", "data-oe-field", "data-oe-xpath", "data-oe-source-id"];

/// `VIEW_MODIFIERS` (ir_ui_view.py:34).
pub const VIEW_MODIFIERS: [&str; 4] = ["column_invisible", "invisible", "readonly", "required"];

/// `QUARTER_PERIODS` (ir_ui_view.py:40): period options of a date filter that
/// are not month/year offsets.
pub const QUARTER_PERIODS: [&str; 4] =
    ["first_quarter", "second_quarter", "third_quarter", "fourth_quarter"];

/// `RELATIVE_PERIODS` (ir_ui_view.py:41): relative ("smart date") options of
/// the companion relative filter.
pub const RELATIVE_PERIODS: [&str; 5] =
    ["today", "this_week", "this_month", "this_quarter", "this_year"];

/// `COMP_REGEX` (ir_ui_view.py:47): detects the reserved `__comp__` keyword
/// in dynamic attributes.
pub const COMP_REGEX: &str = r"(^|[^\w])\s*__comp__\s*([^\w]|$)";

/// The compiled [`COMP_REGEX`].
pub(crate) fn comp_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(COMP_REGEX).unwrap())
}

/// `att_names(name)` (ir_ui_view.py:67): the plain, `t-att-` and `t-attf-`
/// spellings of an attribute name. The helper is defined in the first part of
/// the Python file (unit base-ir-ui-view); duplicated here because the
/// validators of this unit need it.
pub fn att_names(name: &str) -> [String; 3] {
    [name.to_string(), format!("t-att-{name}"), format!("t-attf-{name}")]
}

/// `ref_re` (ir_ui_view.py:49): the `[view_type]_view_ref` keys and values of
/// a field node `context` attribute. Defined in the first part of the Python
/// file (unit base-ir-ui-view); duplicated here for the x2many view
/// fetching. The Python pattern uses backreferences for the quotes, which the
/// `regex` crate does not support: the quotes are captured instead and
/// compared after the match.
pub(crate) fn ref_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?P<ko>["'])(?P<view_type>\w+_view_ref)(?P<kc>["'])\s*:\s*(?P<vo>["'])(?P<view_id>[.\w]+)(?P<vc>["'])"#,
        )
        .unwrap()
    })
}

/// `_get_view_refs(node)` (ir_ui_view.py:1119, unit base-ir-ui-view): extract
/// the `[view_type]_view_ref` keys and values from a node `context`
/// attribute. Duplicated here like [`att_names`]; the integrator may keep a
/// single copy.
pub(crate) fn view_refs(node: &XmlNode<'_>) -> Vec<(String, String)> {
    let Some(context) = node.get("context") else { return Vec::new() };
    ref_re()
        .captures_iter(context)
        .filter(|caps| caps.name("ko").unwrap().as_str() == caps.name("kc").unwrap().as_str())
        .filter(|caps| caps.name("vo").unwrap().as_str() == caps.name("vc").unwrap().as_str())
        .map(|caps| {
            (
                caps.name("view_type").unwrap().as_str().to_string(),
                caps.name("view_id").unwrap().as_str().to_string(),
            )
        })
        .collect()
}

/// `self._raise_view_error(message, node)` (ir_ui_view.py:837, unit
/// base-ir-ui-view): the method lives in the first part of the file; the port
/// calls it dynamically. The `node` argument is serialized because the
/// calling convention carries `Value`s only (the receiver uses it for the
/// error context `line`); the integrator may have to adjust this single call
/// shape when the receiver's port settles on one.
pub(crate) async fn view_error(
    recs: &Records,
    message: String,
    node: Option<&XmlNode<'_>>,
) -> OdooResult<()> {
    let node = match node {
        Some(node) => odoo_tools::xml_utils::serialize::tostring(node)?,
        None => String::new(),
    };
    // Python raises; the port's receiver method returns the error.
    match recs.call("_raise_view_error", &[v!(message), v!(node)], &Object::new()).await {
        Ok(_) => Ok(()),
        Err(error) => Err(error),
    }
}

/// `self._log_view_warning(message, node)` (ir_ui_view.py:862, unit
/// base-ir-ui-view): same calling convention as [`view_error`].
pub(crate) async fn log_view_warning(
    recs: &Records,
    message: String,
    node: Option<&XmlNode<'_>>,
) -> OdooResult<()> {
    let node = match node {
        Some(node) => odoo_tools::xml_utils::serialize::tostring(node)?,
        None => String::new(),
    };
    recs.call("_log_view_warning", &[v!(message), v!(node)], &Object::new()).await?;
    Ok(())
}

/// `_description_searchable` (orm/fields.py:1030): `bool(store or search or
/// compute_sql)` -- `compute_sql` is the stored-related case. The port keeps
/// `store` unset until composition, so `None` means "the default", which is
/// true except for computed fields.
pub(crate) fn field_description_searchable(field: &odoo_orm::fields::FieldDef) -> bool {
    let store = match field.store {
        Some(store) => store,
        None => field.compute.is_none() && field.related.is_none(),
    };
    let compute_sql = field.related.is_some() && store;
    store || field.search.is_some() || compute_sql
}

/// The `node_info` dict Python threads through `_postprocess_view` /
/// `_validate_view` and the tag helpers (ir_ui_view.py). Python also carries
/// the current `name_manager` under the `'name_manager'` key; since the
/// integration pass the port does too (`NameManager` is
/// `crate::models::ir_ui_view_base::NameManager`).
#[derive(Clone)]
pub(crate) struct NodeInfo<'d> {
    /// `'view_type'`: the tag of the root node.
    pub view_type: String,
    /// `'editable'`: whether the node is editable.
    pub editable: bool,
    /// `'validate'`: whether the node is validated (the `__validate__` flag).
    pub validate: bool,
    /// `'mobile'` (an option of `_postprocess_view`).
    pub mobile: bool,
    /// `'model_groups'`: the access groups of the model.
    pub model_groups: Union,
    /// `'view_groups'`: the access groups of the view.
    pub view_groups: Union,
    /// `'name_manager'`: the name manager of the traversal (Python stores the
    /// object itself; the handle shares the state).
    pub name_manager: Option<crate::models::ir_ui_view_base::NameManager>,
    /// `'children'`: when set, the stack loop iterates these nodes instead of
    /// the node's own children.
    pub children: Option<Vec<XmlNode<'d>>>,
}

// ---------------------------------------------------------------------------
// The model descriptions
// ---------------------------------------------------------------------------

/// `self.env['res.groups']._get_group_definitions()` (res_groups.py:581): the
/// group definitions of the registry. The dynamic call returns the data dict
/// (the wire form agreed with unit base-access); `set_definitions_from_value`
/// rebuilds the `SetDefinitions` object Python would return.
pub(crate) async fn group_definitions(recs: &Records) -> OdooResult<SetDefinitions> {
    let ret = recs.model("res.groups").call("_get_group_definitions", &[], &Object::new()).await?;
    match ret {
        Ret::Value(value) => crate::models::res_groups::set_definitions_from_value(&value),
        _ => Err(OdooError::internal(
            "res.groups._get_group_definitions did not return a value",
        )),
    }
}

/// The `node_info` fields the NameManager methods read
/// (`node_info['model_groups'] & node_info['view_groups']` in Python).
pub(crate) fn nm_node_info(
    node_info: &NodeInfo<'_>,
) -> crate::models::ir_ui_view_base::name_manager::NodeInfo {
    crate::models::ir_ui_view_base::name_manager::NodeInfo {
        model_groups: node_info.model_groups.clone(),
        view_groups: node_info.view_groups.clone(),
    }
}

/// The `name_manager` of the traversal (Python reads it from the
/// `node_info['name_manager']` dict key).
pub(crate) fn nm_of(
    node_info: &NodeInfo<'_>,
) -> OdooResult<crate::models::ir_ui_view_base::NameManager> {
    node_info.name_manager.clone().ok_or_else(|| {
        OdooError::internal(
            "node_info carries no name_manager (set by _validate_view/_postprocess_view)",
        )
    })
}

/// A snapshot of `node` for the NameManager methods (`NodeRef`).
pub(crate) fn node_ref(node: &XmlNode<'_>) -> OdooResult<crate::models::ir_ui_view_base::NodeRef> {
    crate::models::ir_ui_view_base::NodeRef::from_node(node)
}

/// `field.groups` as the csv string Python holds (`GroupsSpec::XmlIds`);
/// `None` for a field whose groups are computed by a method.
pub(crate) fn field_groups_xmlids(field: &odoo_orm::fields::FieldDef) -> Option<&str> {
    match &field.groups {
        Some(odoo_orm::fields::GroupsSpec::XmlIds(xmlids)) => Some(xmlids.as_str()),
        _ => None,
    }
}

/// The second part of `IrUiView` (a pure `_inherit = 'ir.ui.view'` extension
/// holding the methods defined between lines 1460 and 2725 of the Python
/// file). Only the methods whose Python signature fits the `Value` calling
/// convention are registered; the tree-walking helpers are plain functions of
/// this module ([`branding`], [`postprocess`], [`validation`]).
pub struct IrUiView2;

impl ModelDef for IrUiView2 {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.ui.view"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_read_template_keys", branding::_read_template_keys),
            Method::new("render_public_asset", branding::render_public_asset).readonly().model(),
            Method::new("_render_template", branding::_render_template),
            Method::new("_validate_custom_views", branding::_validate_custom_views).model(),
            Method::new("_validate_module_views", branding::_validate_module_views).model(),
            Method::new("_create_all_specific_views", branding::_create_all_specific_views),
            Method::new("_get_specific_views", branding::_get_specific_views),
            // Overridden by mail, web_gantt, web_hierarchy, web_map -- the
            // validators of this unit call it dynamically.
            Method::new("_is_qweb_based_view", validation::_is_qweb_based_view),
            // The BaseModel implementation is registered with the private
            // flag (models_create.rs); the override stays unreachable from
            // RPC like every underscore-prefixed method.
            Method::new("_load_records_write", branding::_load_records_write).private(),
            Method::new("_load_records_write_on_cow", branding::_load_records_write_on_cow)
                .private(),
        ]
    }
}

/// The classes of this unit file, in the order of the Python file.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrUiView2), Arc::new(wizard::ResetViewArchWizard)]
}
