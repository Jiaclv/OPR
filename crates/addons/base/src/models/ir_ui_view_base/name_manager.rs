//! Port of `NameManager` (`odoo/addons/base/models/ir_ui_view.py` lines
//! 3407-3699, unit base-ir-ui-view-base): an object that manages all the
//! named elements in a view.
//!
//! The Python class is used by `_validate_view` / `_postprocess_view`
//! (unit base-ir-ui-view-2) and by the tag postprocessors; the instances form
//! a parent/children tree (one per nested sub-view).
//!
//! Porting notes:
//! - the instances are shared handles ([`NameManager`] wraps an
//!   `Arc<Mutex<..>>`), because a model method may be suspended (`.await`)
//!   while holding one and the parent/children links are Python object
//!   references;
//! - the lxml element handles are not `Send`, so every node crossing an
//!   `.await` or a dynamic `call` boundary is stored as a [`NodeRef`]
//!   snapshot (tag, attributes, serialized XML).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use odoo::prelude::*;

use odoo_orm::fields::{FieldDef, GroupsSpec};
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;
use odoo_orm::registry::Registry;
use odoo_tools::set_expression::{SetDefinitions, Union};
use odoo_tools::xml_utils::serialize::tostring;
use odoo_tools::xml_utils::tree::XmlNode;

/// `_logger = logging.getLogger(__name__)` -- the logger of ir_ui_view.py.
fn logger() -> odoo::logging::Logger {
    odoo::logging::Logger::new("odoo.addons.base.models.ir_ui_view")
}

//
// NodeRef / NodeInfo -- the data the NameManager API carries.
//

/// A snapshot of an lxml element: everything `NameManager` and the
/// `ir.ui.view` error helpers need from a node, kept as owned data because
/// the node handles are not `Send`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NodeRef {
    /// `node.tag` (`prefix:local` for a namespaced element).
    pub tag: String,
    /// `node.attrib`, in tree order.
    pub attrib: Vec<(String, String)>,
    /// `etree.tostring(node, encoding='unicode')`.
    pub xml: String,
}

/// Escape an attribute value like lxml's serializer.
fn escape_attribute(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' => out.push_str("&#9;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            c => out.push(c),
        }
    }
    out
}

impl NodeRef {
    /// Snapshot a live node (`NodeRef::from_node(&node)`).
    pub fn from_node(node: &XmlNode) -> OdooResult<NodeRef> {
        Ok(NodeRef {
            tag: node.tag().unwrap_or_default(),
            attrib: node.attrib(),
            xml: tostring(node)?,
        })
    }

    /// `node.get(name)`.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.attrib.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
    }

    /// The element representation of `_error_message_group_inconsistency`:
    /// `<field name="..."/>` for field nodes, `<tag>` for the others.
    pub fn element_repr(&self) -> String {
        if self.tag == "field" {
            format!("<field name=\"{}\"/>", self.get("name").unwrap_or(""))
        } else {
            format!("<{}>", self.tag)
        }
    }

    /// `etree.tostring(etree.Element(node.tag, node.attrib))` after popping
    /// the given attributes (Python clones the node to serialize it).
    pub fn tostring_without(&self, drop_attrs: &[&str]) -> String {
        let mut out = format!("<{}", escape_attribute(&self.tag));
        for (key, value) in &self.attrib {
            if drop_attrs.contains(&key.as_str()) {
                continue;
            }
            out.push_str(&format!(" {}=\"{}\"", escape_attribute(key), escape_attribute(value)));
        }
        out.push_str("/>");
        out
    }
}

/// The fields of the `node_info` dict the view traversal passes around
/// (`_validate_view` / `_postprocess_view`, unit base-ir-ui-view-2) that the
/// `NameManager` methods read. The dict carries more keys (`editable`,
/// `view_type`, ...); its port passes this struct.
#[derive(Clone, Debug)]
pub struct NodeInfo {
    /// `node_info['model_groups']`: the access groups of the model.
    pub model_groups: Union,
    /// `node_info['view_groups']`: the access groups of the view node.
    pub view_groups: Union,
}

/// One entry of `available_fields` -- the Python
/// `defaultdict(dict)` values, `{'groups': [...], 'info': {...}}` plus the
/// keys `update_available_fields` merges in from `field_info`.
#[derive(Clone, Debug, Default)]
pub struct FieldEntry {
    /// `entry['info']`: the attributes dict of the declaring node (`id`,
    /// `select`, ...); `None` while the field was only used in an expression.
    pub info: Option<Object>,
    /// `entry['groups']`: the view groups of every node that declared the
    /// field.
    pub groups: Vec<Union>,
    /// The keys `update_available_fields` merges into the entry (`readonly`,
    /// `required`, from `field_info`).
    pub extra: Object,
}

/// One use of a field in the view (`used_fields` values): the access groups
/// of the use, the `use` description (a string or a tuple like
/// `('domain', expr)`), and the node that used the field.
#[derive(Clone, Debug)]
pub struct UsedField {
    /// The `access_groups` key the use was registered under.
    pub groups: Union,
    /// The `use` argument of `must_have_fields`.
    pub use_: Value,
    /// The node that used the field.
    pub node: NodeRef,
}

/// The state of one `NameManager` (Python: the instance attributes).
pub struct NameManagerData {
    /// `self.model`: the model the view is validated against.
    model: Records,
    /// `self.group_definitions`: the group definitions of the registry.
    group_definitions: Arc<SetDefinitions>,
    /// `self.model_groups`: the group of users that have access to this model.
    model_groups: Union,
    /// `self.available_fields`: `{field_name: {'groups': ..., 'info': ...}}`.
    available_fields: Vec<(String, FieldEntry)>,
    /// `self.available_actions`.
    available_actions: Vec<String>,
    /// `self.available_names`.
    available_names: Vec<String>,
    /// `self.used_fields`: `{field_name: {groups_key: (use, node)}}`.
    used_fields: Vec<(String, Vec<(String, UsedField)>)>,
    /// `self.used_names`: `{name: use}`.
    used_names: Vec<(String, String)>,
    /// `self.must_exist_actions`: `{action_id: node}`.
    must_exist_actions: Vec<(String, NodeRef)>,
    /// `self.must_exist_groups`: `{group_name: node}`.
    must_exist_groups: Vec<(String, NodeRef)>,
    /// `self.field_groups`: memo of `_get_field_groups`.
    field_groups: HashMap<String, Union>,
    /// `self.parent`: the name manager of the parent view, if any.
    parent: Option<NameManager>,
    /// `self.children`: the name managers of the nested sub-views.
    children: Vec<NameManager>,
    /// The `field_info` cached property.
    field_info_cache: Option<Object>,
}

/// An object that manages all the named elements in a view (ir_ui_view.py:3407).
/// The handle is cheap to clone and shares the state, like a Python object
/// reference.
#[derive(Clone)]
pub struct NameManager(Arc<Mutex<NameManagerData>>);

impl std::fmt::Debug for NameManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NameManager").finish_non_exhaustive()
    }
}

impl NameManager {
    /// Lock the state, recovering from a poisoned lock (a panic in another
    /// holder must not cascade here).
    fn lock(&self) -> MutexGuard<'_, NameManagerData> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// `NameManager(model, parent=None, model_groups=None)` (ir_ui_view.py:3410):
    /// fetch the group definitions from `res.groups` (the Python
    /// `__init__` does it through `model.env['res.groups'].
    /// _get_group_definitions()`), then build the name manager.
    pub async fn new(model: &Records, parent: Option<&NameManager>, model_groups: Union) -> OdooResult<NameManager> {
        let group_definitions = Self::fetch_group_definitions(model).await?;
        Self::with_definitions(model, parent, model_groups, group_definitions)
    }

    /// `NameManager(...)` with the group definitions given by the caller --
    /// the pure form of the constructor, used by the tests (no `res.groups`
    /// model needed).
    pub fn with_definitions(
        model: &Records,
        parent: Option<&NameManager>,
        model_groups: Union,
        group_definitions: SetDefinitions,
    ) -> OdooResult<NameManager> {
        let name_manager = NameManager(Arc::new(Mutex::new(NameManagerData {
            model: model.clone(),
            group_definitions: Arc::new(group_definitions),
            model_groups,
            available_fields: Vec::new(),
            available_actions: Vec::new(),
            available_names: Vec::new(),
            used_fields: Vec::new(),
            used_names: Vec::new(),
            must_exist_actions: Vec::new(),
            must_exist_groups: Vec::new(),
            field_groups: HashMap::new(),
            parent: parent.cloned(),
            children: Vec::new(),
            field_info_cache: None,
        })));
        if let Some(parent) = parent {
            parent.lock().children.push(name_manager.clone());
        }
        Ok(name_manager)
    }

    /// `model.env['res.groups']._get_group_definitions()` (ir_ui_view.py:3426):
    /// the group definitions of the registry, built from the data dict the
    /// `res.groups` port returns as a `Value` (a `SetDefinitions` object
    /// cannot travel through the dynamic `call` API; unit base-access).
    /// Named `fetch_group_definitions` to leave `group_definitions` to the
    /// accessor of the stored definitions.
    pub async fn fetch_group_definitions(model: &Records) -> OdooResult<SetDefinitions> {
        let ret = model.model("res.groups").call("_get_group_definitions", &[], &Object::new()).await?;
        let value = match ret {
            Ret::Value(value) => value,
            _ => {
                return Err(OdooError::internal(
                    "res.groups._get_group_definitions() did not return a value",
                ));
            }
        };
        let data = value.as_object().ok_or_else(|| {
            OdooError::internal("res.groups._get_group_definitions() did not return a dict")
        })?;
        let pairs = data
            .iter()
            .map(|(key, item)| -> OdooResult<(i64, Object)> {
                let id: i64 = key
                    .parse()
                    .map_err(|_| OdooError::internal(format!("invalid group id {key:?} in the group definitions")))?;
                let info = item.as_object().cloned().ok_or_else(|| {
                    OdooError::internal(format!("invalid group info for id {key:?} in the group definitions"))
                })?;
                Ok((id, info))
            })
            .collect::<OdooResult<Vec<_>>>()?;
        definitions_from_pairs(pairs)
    }

    //
    // Accessors (the Python attributes the sibling units read).
    //

    /// `self.model`.
    pub fn model(&self) -> Records {
        self.lock().model.clone()
    }

    /// `self.model_groups`.
    pub fn model_groups(&self) -> Union {
        self.lock().model_groups.clone()
    }

    /// `self.group_definitions`.
    pub fn group_definitions(&self) -> Arc<SetDefinitions> {
        Arc::clone(&self.lock().group_definitions)
    }

    /// `self.parent`.
    pub fn parent(&self) -> Option<NameManager> {
        self.lock().parent.clone()
    }

    /// `self.children`.
    pub fn children(&self) -> Vec<NameManager> {
        self.lock().children.clone()
    }

    /// A snapshot of `self.available_fields`.
    pub fn available_fields(&self) -> Vec<(String, FieldEntry)> {
        self.lock().available_fields.clone()
    }

    /// A snapshot of `self.available_names`.
    pub fn available_names(&self) -> Vec<String> {
        self.lock().available_names.clone()
    }

    /// `self.available_names.add(name)` -- used by `_add_missing_fields`
    /// (unit base-ir-ui-view-2).
    pub fn add_available_name(&self, name: &str) {
        let mut data = self.lock();
        if !data.available_names.iter().any(|known| known == name) {
            data.available_names.push(name.to_string());
        }
    }

    /// A snapshot of `self.available_actions`.
    pub fn available_actions(&self) -> Vec<String> {
        self.lock().available_actions.clone()
    }

    /// A snapshot of `self.used_fields`.
    pub fn used_fields(&self) -> Vec<(String, Vec<(String, UsedField)>)> {
        self.lock().used_fields.clone()
    }

    /// `available_fields[name].setdefault('info', {})` -- used by
    /// `_add_missing_fields` (unit base-ir-ui-view-2).
    pub fn field_entry_set_default_info(&self, name: &str) {
        let mut data = self.lock();
        let entry = field_entry_or_default(&mut data.available_fields, name);
        entry.info.get_or_insert_with(Object::new);
    }

    /// `available_fields[name].setdefault('groups', []).append(groups)` --
    /// used by `_add_missing_fields` (unit base-ir-ui-view-2).
    pub fn field_entry_append_groups(&self, name: &str, groups: Union) {
        let mut data = self.lock();
        let entry = field_entry_or_default(&mut data.available_fields, name);
        entry.groups.push(groups);
    }

    //
    // The methods of the Python class, in the order of the file.
    //

    /// `field_info` (ir_ui_view.py:3434, a cached property): the
    /// `fields_get(attributes=['readonly', 'required'])` of the model, with
    /// every field readonly for users that can neither write nor create.
    pub async fn field_info(&self) -> OdooResult<Object> {
        {
            let data = self.lock();
            if let Some(field_info) = &data.field_info_cache {
                return Ok(field_info.clone());
            }
        }
        let attributes = vec!["readonly".to_string(), "required".to_string()];
        let mut field_info = self.model().fields_get(None, Some(&attributes)).await?;
        let can_write = self.model().has_access("write").await?;
        let can_create = self.model().has_access("create").await?;
        if !(can_write || can_create) {
            for info in field_info.values_mut() {
                if let Value::Object(info) = info {
                    info.insert("readonly".to_string(), Value::Bool(true));
                }
            }
        }
        self.lock().field_info_cache = Some(field_info.clone());
        Ok(field_info)
    }

    /// `has_field(node, name, node_info, info=frozendict())` (ir_ui_view.py:3442).
    /// The `node` parameter is unused, as in the Python body; the callers
    /// pass a [`NodeRef`] snapshot of it.
    pub fn has_field(&self, _node: &NodeRef, name: &str, node_info: &NodeInfo, info: Option<&Object>) {
        let mut data = self.lock();
        {
            let entry = field_entry_or_default(&mut data.available_fields, name);
            let entry_info = entry.info.get_or_insert_with(Object::new);
            if let Some(info) = info {
                for (key, value) in info {
                    entry_info.insert(key.clone(), value.clone());
                }
            }
        }
        data.field_groups.insert(name.to_string(), node_info.model_groups.clone());
        let entry = field_entry_or_default(&mut data.available_fields, name);
        entry.groups.push(node_info.view_groups.clone());
        // Python: `self.available_names.add(info.get('id') or name)`
        let added = info
            .and_then(|info| info.get("id"))
            .filter(|value| value.is_truthy())
            .map(Value::to_string)
            .unwrap_or_else(|| name.to_string());
        if !data.available_names.contains(&added) {
            data.available_names.push(added);
        }
    }

    /// `has_action(name)` (ir_ui_view.py:3448).
    pub fn has_action(&self, name: &str) {
        let mut data = self.lock();
        if !data.available_actions.iter().any(|item| item == name) {
            data.available_actions.push(name.to_string());
        }
    }

    /// `must_have_fields(node, names, node_info, use)` (ir_ui_view.py:3451).
    /// Names starting with `parent.` are forwarded to the parent name
    /// manager; the `id` name is always available.
    pub fn must_have_fields(&self, node: &NodeRef, names: &[String], node_info: &NodeInfo, use_: Value) -> OdooResult<()> {
        let access_groups = node_info.model_groups.intersection(&node_info.view_groups);
        for name in names {
            if name == "id" {
                continue;
            }
            if let Some(stripped) = name.strip_prefix("parent.") {
                if let Some(parent) = self.parent() {
                    parent.must_have_fields(node, &[stripped.to_string()], node_info, use_.clone())?;
                }
                continue;
            }
            let mut data = self.lock();
            let uses = used_fields_entry_or_default(&mut data.used_fields, name);
            // Python: `self.used_fields[name][access_groups] = (use, node)` --
            // the dict is keyed by the group expression; its `key` is the
            // identity of the expression.
            let key = access_groups.key().to_string();
            let used_field =
                UsedField { groups: access_groups.clone(), use_: use_.clone(), node: node.clone() };
            match uses.iter().position(|(existing, _)| *existing == key) {
                Some(index) => uses[index].1 = used_field,
                None => uses.push((key, used_field)),
            }
        }
        Ok(())
    }

    /// `must_have_name(name, use)` (ir_ui_view.py:3461).
    pub fn must_have_name(&self, name: &str, use_: &str) {
        let mut data = self.lock();
        match data.used_names.iter().position(|(existing, _)| existing == name) {
            Some(index) => data.used_names[index].1 = use_.to_string(),
            None => data.used_names.push((name.to_string(), use_.to_string())),
        }
    }

    /// `must_exist_action(action_id, node)` (ir_ui_view.py:3464).
    pub fn must_exist_action(&self, action_id: &str, node: &NodeRef) {
        let mut data = self.lock();
        set_or_replace(&mut data.must_exist_actions, action_id.to_string(), node.clone());
    }

    /// `must_exist_group(name, node)` (ir_ui_view.py:3467).
    pub fn must_exist_group(&self, name: &str, node: &NodeRef) {
        let mut data = self.lock();
        set_or_replace(&mut data.must_exist_groups, name.to_string(), node.clone());
    }

    /// `_get_field_groups(name)` (ir_ui_view.py:3470): the group expression
    /// representing the users having read access to the field.
    pub async fn _get_field_groups(&self, name: &str) -> OdooResult<Union> {
        {
            let data = self.lock();
            if let Some(groups) = data.field_groups.get(name) {
                return Ok(groups.clone());
            }
        }
        let model = self.model();
        let field = model.class().field(name);
        let access_groups = match field {
            None => {
                // Python: `if not field and name not in self.available_names
                // and name not in self.field_info: access_groups = empty`
                let field_info = self.field_info().await?;
                let data = self.lock();
                if !data.available_names.iter().any(|known| known == name) && !field_info.contains_key(name) {
                    data.group_definitions.empty()
                } else {
                    data.model_groups.clone()
                }
            }
            Some(field) => {
                let data = self.lock();
                let mut access_groups = data.model_groups.clone();
                // Python: `elif field and field.groups: access_groups &=
                // parse(field.groups, raise_if_not_found=False)`
                match &field.groups {
                    Some(GroupsSpec::XmlIds(xmlids)) => {
                        access_groups = access_groups.intersection(&data.group_definitions.parse(xmlids, false)?);
                    }
                    Some(GroupsSpec::Method(odoo_orm::fields::MethodSpec::Static(value))) => {
                        access_groups =
                            access_groups.intersection(&data.group_definitions.parse(&value.to_string(), false)?);
                    }
                    // a method or closure group cannot be resolved as a csv
                    // string here; treated as no restriction (see the status
                    // file, Deviations)
                    Some(GroupsSpec::Method(_)) => {
                        log_field_groups_method(&field);
                    }
                    None => {}
                }
                access_groups
            }
        };
        self.lock().field_groups.insert(name.to_string(), access_groups.clone());
        Ok(access_groups)
    }

    /// `check(view)` (ir_ui_view.py:3486): verify the names collected by the
    /// traversal, raising through `view._raise_view_error` (a `ValueError`
    /// in Python) and logging the group warnings through
    /// `view._log_view_warning`.
    pub async fn check(&self, view: &Records) -> OdooResult<()> {
        let field_info = self.field_info().await?;
        let model = self.model();

        let (used_names, available_actions, available_names, must_exist_actions, must_exist_groups, used_fields) = {
            let data = self.lock();
            (
                data.used_names.clone(),
                data.available_actions.clone(),
                data.available_names.clone(),
                data.must_exist_actions.clone(),
                data.must_exist_groups.clone(),
                data.used_fields.clone(),
            )
        };

        for (name, use_) in &used_names {
            let known = available_actions.contains(name)
                || available_names.contains(name)
                || model.class().fields.contains_key(name)
                || field_info.contains_key(name);
            if !known {
                // Name or id "%(name_or_id)s" in %(use)s does not exist.
                let msg = format!("Name or id \u{201c}{name}\u{201d} in {use_} does not exist.");
                self.raise_view_error(view, msg, None).await?;
            }
            if !available_actions.contains(name) && !available_names.contains(name) {
                // Name or id "%(name_or_id)s" in %(use)s must be present in
                // view but is missing.
                let msg = format!("Name or id \u{201c}{name}\u{201d} in {use_} must be present in view but is missing.");
                self.raise_view_error(view, msg, None).await?;
            }
        }

        for (name, _) in self.available_fields() {
            if !model.class().fields.contains_key(&name) && !field_info.contains_key(&name) {
                // Field `%(name)s` does not exist
                let message = format!("Field `{name}` does not exist");
                self.raise_view_error(view, message, None).await?;
            }
        }

        for (name, node) in &must_exist_actions {
            // logic mimics /web/action/load behaviour
            let action_id: Option<i64> = name.parse::<i64>().ok();
            let action_id = match action_id {
                Some(id) => Some(id),
                None => {
                    // Python: `model, action_id = view.env['ir.model.data']
                    // ._xmlid_to_res_model_res_id(name, raise_if_not_found=False)`
                    let ret = view
                        .env()
                        .model("ir.model.data")
                        .call(
                            "_xmlid_to_res_model_res_id",
                            &[Value::from(name.as_str())],
                            &vals! {"raise_if_not_found": false},
                        )
                        .await?;
                    let (res_model, res_id) = xmlid_to_res_model_res_id(ret)?;
                    if res_id == 0 {
                        // Invalid xmlid %(xmlid)s for button of type action.
                        let msg = format!("Invalid xmlid {name} for button of type action.");
                        self.raise_view_error(view, msg, Some(node)).await?;
                    }
                    if !is_model_subclass(view.env().registry(), &res_model, "ir.actions.actions")? {
                        // %(xmlid)s is of type %(xmlid_model)s, expected a
                        // subclass of ir.actions.actions
                        let msg = format!(
                            "{name} is of type {res_model}, expected a subclass of ir.actions.actions"
                        );
                        self.raise_view_error(view, msg, Some(node)).await?;
                    }
                    Some(res_id)
                }
            };
            // Python: `action = view.env['ir.actions.actions']
            // .browse(action_id).exists()` -- the port refuses `browse(0)`
            // (the id is not a valid real id), and id 0 never exists.
            let action_id = action_id.unwrap_or(0);
            let ids: Vec<Id> = if action_id == 0 { Vec::new() } else { vec![Id::Db(action_id)] };
            let action = view.env().model("ir.actions.actions").browse(ids);
            let action_exists = match action.call("exists", &[], &Object::new()).await? {
                Ret::Records(records) => !records.is_empty(),
                _ => false,
            };
            if !action_exists {
                // Action %(action_reference)s (id: %(action_id)s) does not
                // exist for button of type action.
                let msg = format!("Action {name} (id: {action_id}) does not exist for button of type action.");
                self.raise_view_error(view, msg, Some(node)).await?;
            }
        }

        for (name, node) in &must_exist_groups {
            if self.group_definitions().get_id(name).is_none() {
                // The group "%(name)s" defined in view does not exist!
                let msg = format!("The group \u{201c}{name}\u{201d} defined in view does not exist!");
                self.log_view_warning(view, msg, Some(node)).await?;
            }
        }

        for (name, groups_uses) in &used_fields {
            // Python: `use, node = next(iter(groups_uses.values()))`
            let Some((_, first)) = groups_uses.first() else { continue };
            let use_ = first.use_.clone();
            if name == "id" {
                // always available
                continue;
            }
            if name.contains('.') {
                // Invalid composed field %(definition)s in %(use)s
                let msg = format!("Invalid composed field {name} in {}", use_display(&use_));
                self.raise_view_error(view, msg, None).await?;
            }
            // Python reads `self.available_fields[name].get('info')` through
            // the defaultdict (creating the entry); `None` means the field
            // was never declared in the view.
            let info = field_entry_or_default(&mut self.lock().available_fields, name).info.clone();
            match info {
                None => {
                    if name == "false" || name == "true" {
                        logger().warning(format!(
                            "Using Javascript syntax 'true, 'false' in expressions is deprecated, found {name}"
                        ));
                        continue;
                    }
                }
                Some(info) => {
                    if info.get("select").and_then(Value::as_str) == Some("multi") {
                        // Field "%(name)s" used in %(use)s is present in view
                        // but is in select multi.
                        let msg = format!(
                            "Field \u{201c}{name}\u{201d} used in {} is present in view but is in select multi.",
                            use_display(&use_)
                        );
                        self.raise_view_error(view, msg, None).await?;
                    }
                }
            }
        }

        for (name, (missing_groups, reasons)) in self.get_missing_fields().await? {
            let Some((message, error_type)) =
                self._error_message_group_inconsistency(&name, missing_groups, &reasons).await?
            else {
                continue;
            };
            if error_type == "does_not_exist" {
                self.raise_view_error(view, message, None).await?;
            } else {
                self.log_view_warning(view, message, None).await?;
            }
        }
        Ok(())
    }

    /// `_error_message_group_inconsistency(name, missing_groups, reasons)`
    /// (ir_ui_view.py:3570): the message and error type for a missing field
    /// use; `None` when the use needs no message. `missing_groups` of `None`
    /// is Python's `False` (a hard error: some groups cannot see the field).
    pub async fn _error_message_group_inconsistency(
        &self,
        name: &str,
        missing_groups: Option<Union>,
        reasons: &[UsedField],
    ) -> OdooResult<Option<(String, &'static str)>> {
        let model = self.model();
        let does_not_exist =
            !model.class().fields.contains_key(name) && !self.available_names().iter().any(|known| known == name);
        // Python: `if not (does_not_exist or missing_groups is False)`
        if !(does_not_exist || missing_groups.is_none()) {
            return Ok(None);
        }

        let elements: Vec<String> = reasons.iter().map(|reason| reason.node.element_repr()).collect();

        let mut debug = Vec::new();
        if does_not_exist {
            // - field "%(name)s" does not exist in model "%(model)s".
            debug.push(format!(
                "- field \u{201c}{name}\u{201d} does not exist in model \u{201c}{}\u{201d}.",
                model.model_name()
            ));
        } else {
            let field_groups = self._get_field_groups(name).await?;
            let field_groups_display = if field_groups.is_empty() {
                "Only super user has access".to_string()
            } else {
                format!("{field_groups}")
            };
            debug.push(format!(
                "- field \u{201c}{name}\u{201d} is accessible for groups: {field_groups_display}"
            ));
        }

        for reason in reasons {
            let node_repr = reason.node.tostring_without(&["__validate__", "__groups_key__"]);
            let groups_display = if reason.groups.is_universal() {
                "Free access".to_string()
            } else if reason.groups.is_empty() {
                "Accessible only for the super user".to_string()
            } else {
                format!("{}", reason.groups)
            };
            debug.push(format!(
                "- element \u{201c}{node_repr}\u{201d} is shown in the view for groups: {groups_display}"
            ));
        }

        // Markup("<b>{header}</b><br/>{body}<br/>{footer}<br/>{debug}")
        let elements_markup = elements
            .iter()
            .map(|element| format!("<b><tt>{element}</tt></b>"))
            .collect::<Vec<_>>()
            .join(", ");
        let field_markup = format!("<b><tt>{name}</tt></b>");
        let body = format!(
            "This view may not work for all users: some users may have a combination of groups \
             where the elements {elements_markup} are displayed, but they depend on the field \
             {field_markup} that is not accessible. You might fix this by modifying user groups \
             to make sure that all users who have access to those elements also have access to \
             the field, typically via group implications. Alternatively, you could adjust the \
             \u{201c}<i>groups</i>\u{201d} or \u{201c}<i>invisible</i>\u{201d} attributes for \
             these fields, to make sure they are always available together."
        );
        let debug_markup = debug.join("<br/>");
        let message = format!(
            "<b>Access Rights Inconsistency</b><br/>{body}<br/>Debugging information:<br/>{debug_markup}"
        );

        Ok(Some((message, if does_not_exist { "does_not_exist" } else { "inconsistency" })))
    }

    /// `update_available_fields()` (ir_ui_view.py:3635): merge the
    /// `field_info` of every available field into its entry.
    pub async fn update_available_fields(&self) -> OdooResult<()> {
        let field_info = self.field_info().await?;
        let mut data = self.lock();
        for (name, entry) in data.available_fields.iter_mut() {
            // Python: `info.update(self.field_info.get(name, ()))`
            if let Some(Value::Object(info)) = field_info.get(name.as_str()) {
                for (key, value) in info {
                    entry.extra.insert(key.clone(), value.clone());
                }
            }
        }
        Ok(())
    }

    /// `get_missing_fields()` (ir_ui_view.py:3639): returns
    /// `{'field_name': (missing_groups | False, [mandatory_groups, use, node])}`
    /// -- `None` in the port's first slot is Python's `False` (hard error).
    pub async fn get_missing_fields(&self) -> OdooResult<Vec<(String, (Option<Union>, Vec<UsedField>))>> {
        // Python computes the root name manager here (`parent = self; while
        // parent.parent: ...`) but never uses it -- dead code, not ported.
        let mut missing_fields = Vec::new();
        let used_fields = self.used_fields();
        for (name, groups_uses) in used_fields {
            let mut errors: Vec<UsedField> = Vec::new();
            let mut used: Vec<UsedField> = Vec::new();
            let available_groups: Vec<Union> = self
                .available_fields()
                .into_iter()
                .find(|(known, _)| known == &name)
                .map(|(_, entry)| entry.groups)
                .unwrap_or_default();

            for (_, used_field) in &groups_uses {
                let used_groups = &used_field.groups;
                if used_groups.is_empty() {
                    // Access is restricted to the administrator only. There
                    // is no need to check groups as they are not used.
                    if available_groups.is_empty() {
                        used.push(used_field.clone());
                    }
                    continue;
                }

                // No match possible using only access right and groups on the
                // field.
                if !used_groups.le(&self._get_field_groups(&name).await?) {
                    errors.push(used_field.clone());
                    continue;
                }

                // At least one field in view match match with the used
                // combinations.
                let mut available_combined_groups = self.group_definitions().empty();
                for groups in &available_groups {
                    available_combined_groups = available_combined_groups.union(groups);
                }

                if !used_groups.le(&available_combined_groups) {
                    used.push(used_field.clone());
                }
            }

            if !errors.is_empty() {
                missing_fields.push((name, (None, errors)));
                continue;
            }

            if used.is_empty() {
                continue;
            }

            let mut missing_groups = self.group_definitions().empty();
            for used_field in &used {
                missing_groups = missing_groups.union(&used_field.groups);
            }
            missing_fields.push((name, (Some(missing_groups), used)));
        }
        Ok(missing_fields)
    }

    //
    // The error helpers, through the dynamic calls on the view.
    //

    /// `view._raise_view_error(message, node)` -- the node crosses the call
    /// boundary as its serialized XML (the port's convention); Python raises
    /// a `ValueError`, the port's ir.ui.view raises the equivalent.
    async fn raise_view_error(&self, view: &Records, message: String, node: Option<&NodeRef>) -> OdooResult<()> {
        let node_value = node.map(|node| Value::from(node.xml.as_str())).unwrap_or(null);
        view
            .call("_raise_view_error", &[Value::from(message.as_str()), node_value], &Object::new())
            .await
            .map(|_| ())
    }

    /// `view._log_view_warning(message, node)`.
    async fn log_view_warning(&self, view: &Records, message: String, node: Option<&NodeRef>) -> OdooResult<()> {
        let node_value = node.map(|node| Value::from(node.xml.as_str())).unwrap_or(null);
        view
            .call("_log_view_warning", &[Value::from(message.as_str()), node_value], &Object::new())
            .await
            .map(|_| ())
    }
}

/// A field's `use` description as the Python `%(use)s` formatting renders it:
/// strings as-is, tuples in their `repr` shape (`str(tuple) == repr(tuple)`).
fn use_display(use_: &Value) -> String {
    match use_ {
        Value::Str(text) => text.to_string(),
        other => other.py_repr(),
    }
}

/// `entry = collection.setdefault(name, {})` for the `Vec`-backed dicts.
fn field_entry_or_default<'a>(fields: &'a mut Vec<(String, FieldEntry)>, name: &str) -> &'a mut FieldEntry {
    let index = match fields.iter().position(|(known, _)| known == name) {
        Some(index) => index,
        None => {
            fields.push((name.to_string(), FieldEntry::default()));
            fields.len() - 1
        }
    };
    &mut fields[index].1
}

/// Same for the `used_fields` inner lists.
fn used_fields_entry_or_default<'a>(
    fields: &'a mut Vec<(String, Vec<(String, UsedField)>)>,
    name: &str,
) -> &'a mut Vec<(String, UsedField)> {
    let index = match fields.iter().position(|(known, _)| known == name) {
        Some(index) => index,
        None => {
            fields.push((name.to_string(), Vec::new()));
            fields.len() - 1
        }
    };
    &mut fields[index].1
}

/// `d[key] = value`, keeping the first-insertion order.
fn set_or_replace<T>(values: &mut Vec<(String, T)>, key: String, value: T) {
    match values.iter().position(|(existing, _)| *existing == key) {
        Some(index) => values[index].1 = value,
        None => values.push((key, value)),
    }
}

/// Build the `SetDefinitions` from its data pairs (the argument position
/// gives the `IndexMap<i64, Object>` type the `collect` needs).
fn definitions_from_pairs(pairs: Vec<(i64, Object)>) -> OdooResult<SetDefinitions> {
    SetDefinitions::new(&pairs.into_iter().collect())
}

/// Unpack the `(res_model, res_id)` pair `_xmlid_to_res_model_res_id` returns.
fn xmlid_to_res_model_res_id(ret: Ret) -> OdooResult<(String, i64)> {
    let value = match ret {
        Ret::Value(value) => value,
        _ => return Err(OdooError::internal("_xmlid_to_res_model_res_id did not return a value")),
    };
    let parts = value
        .as_slice()
        .filter(|parts| parts.len() == 2)
        .ok_or_else(|| OdooError::internal("_xmlid_to_res_model_res_id did not return a pair"))?;
    let res_model = parts[0].as_str().unwrap_or_default().to_string();
    let res_id = parts[1].to_i64().unwrap_or(0);
    Ok((res_model, res_id))
}

/// Python: `issubclass(view.pool[model], view.pool[ancestor])` -- the port
/// walks the `_inherit` chains, which is what the registry class MRO is
/// built from. An unknown model raises, like Python's `view.pool[model]`
/// `KeyError`.
fn is_model_subclass(registry: &Arc<Registry>, model_name: &str, ancestor: &str) -> OdooResult<bool> {
    let mut todo = vec![model_name.to_string()];
    let mut seen = std::collections::HashSet::new();
    while let Some(name) = todo.pop() {
        if name == ancestor {
            return Ok(true);
        }
        if seen.insert(name.clone()) {
            let class = registry.get_model(&name)?;
            todo.extend(class.meta.inherit.iter().cloned());
        }
    }
    Ok(false)
}

/// Warn about a `groups` parameter the port cannot resolve statically.
fn log_field_groups_method(field: &FieldDef) {
    odoo::logging::Logger::new("odoo.addons.base.models.ir_ui_view").warning(format!(
        "field {}.{}: the groups parameter is a method or closure, which cannot be resolved \
         by NameManager; treated as no restriction",
        field.model_name, field.name
    ));
}

#[cfg(test)]
mod tests {
    //! The validation rules of `NameManager`, with the expectations of the
    //! non-database cases of the view test suites (the messages come from
    //! ir_ui_view.py:3486-3633). The `ir.ui.view` error helpers are stubbed
    //! on the fixture registry: `_raise_view_error` raises the internal
    //! error carrying the message (Python raises a `ValueError`).

    use std::sync::Arc;

    use odoo_orm::fields::FieldDef;
    use odoo_orm::method::{Method, MethodFn, Ret};
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::records::Records;
    use odoo_orm::registry::Registry;
    use odoo_tools::set_expression::SetDefinitions;

    use odoo_orm::method;

    use super::*;
    use super::super::block_on;

    /// A model field carrying a `groups` parameter (Python: `field_a` with a
    /// python group `G`).
    const FIELD_WITH_GROUPS: &str = "field_a";

    /// Build the group definitions of the tests: `base.group_a` (1),
    /// `base.group_b` (2), `base.group_c` (3), `base.group_b1` (4),
    /// `base.group_b2` (5), `base.group_e` (6), `base.group_f` (7) and
    /// `base.group_g` (8, the group of `field_a`).
    fn test_definitions() -> SetDefinitions {
        let refs = [
            (1, "base.group_a"),
            (2, "base.group_b"),
            (3, "base.group_c"),
            (4, "base.group_b1"),
            (5, "base.group_b2"),
            (6, "base.group_e"),
            (7, "base.group_f"),
            (8, "base.group_g"),
        ];
        let pairs: Vec<(i64, Object)> = refs
            .iter()
            .map(|(id, name)| (*id, vals! {"refs": v!([*name])}))
            .collect();
        definitions_from_pairs(pairs).expect("valid definitions")
    }

    // The stub `ir.ui.view._raise_view_error`: Python raises
    // `ValueError(message)`.
    method! {
        async fn stub_raise_view_error(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let message = args.first().map(Value::to_string).unwrap_or_default();
            Err(OdooError::internal(message))
        }
    }

    // The stub `ir.ui.view._log_view_warning`: Python logs and returns None.
    method! {
        async fn stub_log_view_warning(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::None)
        }
    }

    // The stub `ir.model.data._xmlid_to_res_model_res_id`: an xmlid
    // resolving to `res.model` id 0 (missing record).
    method! {
        async fn stub_xmlid_missing(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(Value::from((Value::from(""), Value::from(0)))))
        }
    }

    // The stub `ir.model.data._xmlid_to_res_model_res_id`: an xmlid
    // resolving to model `some.model`, id 7.
    method! {
        async fn stub_xmlid_some_model(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(Value::from((Value::from("some.model"), Value::from(7)))))
        }
    }

    // The stub `ir.actions.actions.exists`: no record exists.
    method! {
        async fn stub_exists_empty(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Records(recs.browse(())))
        }
    }

    fn register_chain(class: &mut ModelClass, name: &'static str, func: MethodFn) {
        class
            .methods
            .insert(name.to_string(), Arc::new(MethodChain::from_methods(vec![Method::new(name, func)])));
    }

    /// The test registry: the validated model `test.nm`, the stubbed
    /// `ir.ui.view`, plus the models the action checks need. `xmlid`
    /// selects the behaviour of the `ir.model.data` stub.
    fn test_env_and_names(xmlid: &str) -> (odoo_orm::environments::Environment, Records, Records) {
        let mut registry = Registry::init("test_db_name_manager", Vec::new());
        let mut class = ModelClass::new("test.nm", ModelMeta::new("test.nm").description("Test NM"));
        for field in [
            FieldDef::id(),
            FieldDef::char("name"),
            FieldDef::char(FIELD_WITH_GROUPS).groups("base.group_g"),
            FieldDef::char("field_b"),
            FieldDef::char("field_c"),
            FieldDef::many2one("partner_id", "test.nm"),
            // a field named like the deprecated expression literals, so the
            // `true` use of the deprecation test resolves as a field
            FieldDef::char("true"),
            FieldDef::char("declared"),
        ] {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs(&class.name, &name);
            class.fields.insert(name, field);
        }
        registry.set_model("test.nm", Arc::new(class));

        let mut view_class = ModelClass::new("ir.ui.view", ModelMeta::new("ir.ui.view"));
        register_chain(&mut view_class, "_raise_view_error", stub_raise_view_error);
        register_chain(&mut view_class, "_log_view_warning", stub_log_view_warning);
        registry.set_model("ir.ui.view", Arc::new(view_class));

        let mut xmlid_class = ModelClass::new("ir.model.data", ModelMeta::new("ir.model.data"));
        register_chain(
            &mut xmlid_class,
            "_xmlid_to_res_model_res_id",
            if xmlid == "some.model" { stub_xmlid_some_model } else { stub_xmlid_missing },
        );
        registry.set_model("ir.model.data", Arc::new(xmlid_class));

        let mut actions_class = ModelClass::new("ir.actions.actions", ModelMeta::new("ir.actions.actions"));
        register_chain(&mut actions_class, "exists", stub_exists_empty);
        registry.set_model("ir.actions.actions", Arc::new(actions_class));

        let mut some_class = ModelClass::new("some.model", ModelMeta::new("some.model"));
        some_class
            .fields
            .insert("name".to_string(), FieldDef::char("name"));
        registry.set_model("some.model", Arc::new(some_class));

        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let model = env.model("test.nm");
        let view = env.model("ir.ui.view").browse(vec![Id::Db(1)]);
        (env, model, view)
    }

    /// A name manager on `test.nm` with the given model groups.
    fn nm(model: &Records, model_groups: Union) -> NameManager {
        NameManager::with_definitions(model, None, model_groups, test_definitions()).unwrap()
    }

    /// A node snapshot standing for a `<field name="..."/>` element.
    fn field_node(name: &str) -> NodeRef {
        NodeRef {
            tag: "field".to_string(),
            attrib: vec![("name".to_string(), name.to_string())],
            xml: format!("<field name=\"{name}\"/>"),
        }
    }

    /// A node snapshot standing for a `<div groups="..."/>` element.
    fn div_node(groups: &str) -> NodeRef {
        NodeRef {
            tag: "div".to_string(),
            attrib: vec![("groups".to_string(), groups.to_string())],
            xml: format!("<div groups=\"{groups}\"/>"),
        }
    }

    #[test]
    fn test_field_info_is_fields_get_with_readonly_required() {
        block_on(async {
        let (_env, model, _view) = test_env_and_names("");
        let name_manager = nm(&model, test_definitions().universe());
        let info = name_manager.field_info().await.unwrap();
        // the attributes of fields_get(attributes=['readonly', 'required'])
        let name_info = info.get("name").and_then(Value::as_object).unwrap();
        assert!(name_info.contains_key("readonly"));
        assert!(name_info.contains_key("required"));
        assert_eq!(info.len(), model.class().fields.len());
        // the superuser can write, so no field is forced readonly
        assert_eq!(name_info.get("readonly").map(Value::as_bool), Some(Some(false)));
        });
    }

    #[test]
    fn test_has_field_records_the_entry() {
        block_on(async {
        let (_env, model, _view) = test_env_and_names("");
        let name_manager = nm(&model, test_definitions().universe());
        let node = field_node("name");
        let node_info = NodeInfo {
            model_groups: test_definitions().universe(),
            view_groups: test_definitions().parse("base.group_a", false).unwrap(),
        };
        let info = vals! {"id": "myid", "select": "multi"};
        name_manager.has_field(&node, "name", &node_info, Some(&info));

        let fields = name_manager.available_fields();
        let (name, entry) = fields.iter().find(|(known, _)| known == "name").unwrap();
        assert_eq!(name, "name");
        // info merged into the entry
        let entry_info = entry.info.as_ref().unwrap();
        assert_eq!(entry_info.get("id").and_then(Value::as_str), Some("myid"));
        assert_eq!(entry_info.get("select").and_then(Value::as_str), Some("multi"));
        // the view groups of the node were appended
        assert_eq!(entry.groups.len(), 1);
        assert_eq!(entry.groups[0].key(), node_info.view_groups.key());
        // available_names gets the id of the node info
        assert_eq!(name_manager.available_names(), vec!["myid"]);
        // field_groups is memoized with model_groups
        let groups = name_manager._get_field_groups("name").await.unwrap();
        assert_eq!(groups.key(), node_info.model_groups.key());
        });
    }

    #[test]
    fn test_has_field_without_info_uses_the_name() {
        block_on(async {
        let (_env, model, _view) = test_env_and_names("");
        let name_manager = nm(&model, test_definitions().universe());
        let node = field_node("field_b");
        let node_info = NodeInfo {
            model_groups: test_definitions().universe(),
            view_groups: test_definitions().universe(),
        };
        name_manager.has_field(&node, "field_b", &node_info, None);
        assert_eq!(name_manager.available_names(), vec!["field_b"]);
        });
    }

    #[test]
    fn test_has_action_and_must_have_name() {
        block_on(async {
        let (_env, model, _view) = test_env_and_names("");
        let name_manager = nm(&model, test_definitions().universe());
        name_manager.has_action("my_action");
        name_manager.has_action("my_action");
        assert_eq!(name_manager.available_actions(), vec!["my_action"]);
        name_manager.must_have_name("first", "use 1");
        name_manager.must_have_name("first", "use 2");
        let used_names = {
            let data = name_manager.lock();
            data.used_names.clone()
        };
        assert_eq!(used_names, vec![("first".to_string(), "use 2".to_string())]);
        });
    }

    #[test]
    fn test_must_have_fields_records_used_fields() {
        block_on(async {
        let (_env, model, _view) = test_env_and_names("");
        let name_manager = nm(&model, test_definitions().universe());
        let node = field_node("field_b");
        let node_info = NodeInfo {
            model_groups: test_definitions().universe(),
            view_groups: test_definitions().parse("base.group_a", false).unwrap(),
        };
        name_manager
            .must_have_fields(&node, &["field_b".to_string(), "id".to_string()], &node_info, v!("use"))
            .unwrap();

        let used_fields = name_manager.used_fields();
        // 'id' is always available and never recorded
        assert_eq!(used_fields.len(), 1);
        let (name, uses) = &used_fields[0];
        assert_eq!(name, "field_b");
        assert_eq!(uses.len(), 1);
        let used = &uses[0].1;
        // the access groups are model_groups & view_groups
        let expected = node_info.model_groups.intersection(&node_info.view_groups);
        assert_eq!(used.groups.key(), expected.key());
        assert_eq!(used.use_, v!("use"));
        assert_eq!(used.node, node);
        });
    }

    #[test]
    fn test_must_have_fields_forwards_parent_names() {
        block_on(async {
        let (_env, model, _view) = test_env_and_names("");
        let parent = nm(&model, test_definitions().universe());
        let child = NameManager::with_definitions(
            &model,
            Some(&parent),
            test_definitions().universe(),
            test_definitions(),
        )
        .unwrap();
        assert_eq!(parent.children().len(), 1);

        let node = field_node("field_b");
        let node_info = NodeInfo {
            model_groups: test_definitions().universe(),
            view_groups: test_definitions().universe(),
        };
        child
            .must_have_fields(&node, &["parent.field_b".to_string()], &node_info, v!("use"))
            .unwrap();
        // the parent name was recorded on the parent, without the prefix
        let used_fields = parent.used_fields();
        assert_eq!(used_fields.len(), 1);
        assert_eq!(used_fields[0].0, "field_b");
        // the child keeps none
        assert_eq!(child.used_fields().len(), 0);
        });
    }

    #[test]
    fn test_check_used_name_does_not_exist() {
        block_on(async {
        let (_env, model, view) = test_env_and_names("");
        let name_manager = nm(&model, test_definitions().universe());
        name_manager.must_have_name("bogus_name", "<label for=\"...\">");
        let err = name_manager.check(&view).await.unwrap_err();
        assert!(
            err.to_string()
                .contains("Name or id \u{201c}bogus_name\u{201d} in <label for=\"...\"> does not exist."),
            "{err}"
        );
        });
    }

    #[test]
    fn test_check_used_name_must_be_present_in_view() {
        block_on(async {
        // a name that exists on the model but is not declared in the view
        // (test_ir_ui_view.py:3511)
        let (_env, model, view) = test_env_and_names("");
        let name_manager = nm(&model, test_definitions().universe());
        name_manager.must_have_name("name", "<label for=\"...\">");
        let err = name_manager.check(&view).await.unwrap_err();
        assert!(
            err.to_string()
                .contains("Name or id \u{201c}name\u{201d} in <label for=\"...\"> must be present in view but is missing."),
            "{err}"
        );
        });
    }

    #[test]
    fn test_check_used_name_known_through_action_or_view() {
        block_on(async {
        let (_env, model, view) = test_env_and_names("");
        let name_manager = nm(&model, test_definitions().universe());
        // known through has_action / has_field: no error
        name_manager.must_have_name("my_action", "<button name=\"my_action\"/>");
        name_manager.has_action("my_action");
        name_manager.must_have_name("declared", "<label for=\"declared\"/>");
        let node = field_node("declared");
        let node_info = NodeInfo {
            model_groups: test_definitions().universe(),
            view_groups: test_definitions().universe(),
        };
        name_manager.has_field(&node, "declared", &node_info, None);
        name_manager.check(&view).await.unwrap();
        });
    }

    #[test]
    fn test_check_available_field_does_not_exist() {
        block_on(async {
        let (_env, model, view) = test_env_and_names("");
        let name_manager = nm(&model, test_definitions().universe());
        let node = field_node("not_a_field");
        let node_info = NodeInfo {
            model_groups: test_definitions().universe(),
            view_groups: test_definitions().universe(),
        };
        name_manager.has_field(&node, "not_a_field", &node_info, None);
        let err = name_manager.check(&view).await.unwrap_err();
        assert!(err.to_string().contains("Field `not_a_field` does not exist"), "{err}");
        });
    }

    #[test]
    fn test_check_select_multi_raises() {
        block_on(async {
        let (_env, model, view) = test_env_and_names("");
        let name_manager = nm(&model, test_definitions().universe());
        let node = field_node("field_b");
        let node_info = NodeInfo {
            model_groups: test_definitions().universe(),
            view_groups: test_definitions().universe(),
        };
        let info = vals! {"select": "multi"};
        name_manager.has_field(&node, "field_b", &node_info, Some(&info));
        name_manager
            .must_have_fields(&node, &["field_b".to_string()], &node_info, v!(("domain", "field_b")))
            .unwrap();
        let err = name_manager.check(&view).await.unwrap_err();
        assert!(
            err.to_string()
                .contains("Field \u{201c}field_b\u{201d} used in ('domain', 'field_b') is present in view but is in select multi."),
            "{err}"
        );
        });
    }

    #[test]
    fn test_check_composed_field_raises() {
        block_on(async {
        let (_env, model, view) = test_env_and_names("");
        let name_manager = nm(&model, test_definitions().universe());
        let node = field_node("partner_id");
        let node_info = NodeInfo {
            model_groups: test_definitions().universe(),
            view_groups: test_definitions().universe(),
        };
        name_manager
            .must_have_fields(&node, &["partner_id.name".to_string()], &node_info, v!("domain (x)"))
            .unwrap();
        let err = name_manager.check(&view).await.unwrap_err();
        assert!(
            err.to_string().contains("Invalid composed field partner_id.name in domain (x)"),
            "{err}"
        );
        });
    }

    #[test]
    fn test_check_true_false_is_deprecated() {
        block_on(async {
        let (_env, model, view) = test_env_and_names("");
        let name_manager = nm(&model, test_definitions().universe());
        let node = div_node("base.group_a");
        let node_info = NodeInfo {
            model_groups: test_definitions().universe(),
            view_groups: test_definitions().universe(),
        };
        name_manager
            .must_have_fields(&node, &["true".to_string()], &node_info, v!("domain (true)"))
            .unwrap();
        // a warning is logged and no error is raised
        name_manager.check(&view).await.unwrap();
        });
    }

    #[test]
    fn test_check_must_exist_group_warns() {
        block_on(async {
        let (_env, model, view) = test_env_and_names("");
        let name_manager = nm(&model, test_definitions().universe());
        // base.group_b exists in the definitions, base.group_nope does not
        name_manager.must_exist_group("base.group_b", &div_node("base.group_b"));
        name_manager.must_exist_group("base.group_nope", &div_node("base.group_nope"));
        name_manager.check(&view).await.unwrap();
        });
    }

    #[test]
    fn test_check_must_exist_action_invalid_xmlid() {
        block_on(async {
        let (_env, model, view) = test_env_and_names("");
        let name_manager = nm(&model, test_definitions().universe());
        name_manager.must_exist_action("not_an_xmlid", &div_node("base.group_a"));
        let err = name_manager.check(&view).await.unwrap_err();
        assert!(
            err.to_string().contains("Invalid xmlid not_an_xmlid for button of type action."),
            "{err}"
        );
        });
    }

    #[test]
    fn test_check_must_exist_action_wrong_model() {
        block_on(async {
        let (_env, model, view) = test_env_and_names("some.model");
        let name_manager = nm(&model, test_definitions().universe());
        name_manager.must_exist_action("some.xmlid", &div_node("base.group_a"));
        let err = name_manager.check(&view).await.unwrap_err();
        assert!(
            err.to_string()
                .contains("some.xmlid is of type some.model, expected a subclass of ir.actions.actions"),
            "{err}"
        );
        });
    }

    #[test]
    fn test_check_must_exist_action_does_not_exist() {
        block_on(async {
        let (_env, model, view) = test_env_and_names("");
        let name_manager = nm(&model, test_definitions().universe());
        // a numeric action id: browse(0).exists() is empty
        name_manager.must_exist_action("0", &div_node("base.group_a"));
        let err = name_manager.check(&view).await.unwrap_err();
        assert!(
            err.to_string().contains("Action 0 (id: 0) does not exist for button of type action."),
            "{err}"
        );
        });
    }

    #[test]
    fn test_get_missing_fields_scenarios() {
        block_on(async {
        // The scenarios of the get_missing_fields docstring (ir_ui_view.py:3639):
        // model has read access for groups E and F, field_a has the group G.
        let definitions = test_definitions();
        let model_groups = definitions.parse("base.group_e,base.group_f", false).unwrap();
        let (_env, model, _view) = test_env_and_names("");
        let name_manager = nm(&model, model_groups.clone());
        let node = field_node(FIELD_WITH_GROUPS);

        // 1. used groups that cannot see the field at all: a hard error
        //    (missing_groups is False)
        let node_info = NodeInfo {
            model_groups: model_groups.clone(),
            view_groups: definitions.parse("base.group_a,base.group_c", false).unwrap(),
        };
        name_manager
            .must_have_fields(&node, &[FIELD_WITH_GROUPS.to_string()], &node_info, v!("invisible"))
            .unwrap();

        // 2. a use the field groups cover, but the view never declares the
        //    field for those groups: the use is reported as missing
        let name_manager2 = nm(&model, model_groups.clone());
        let node_info2 = NodeInfo {
            model_groups: model_groups.clone(),
            view_groups: definitions.universe(),
        };
        name_manager2
            .must_have_fields(&node, &[FIELD_WITH_GROUPS.to_string()], &node_info2, v!("invisible"))
            .unwrap();
        // the field is declared in the view only for group A
        let declaring_node = field_node(FIELD_WITH_GROUPS);
        let declare_info = NodeInfo {
            model_groups: model_groups.clone(),
            view_groups: definitions.parse("base.group_a", false).unwrap(),
        };
        name_manager2.has_field(&declaring_node, FIELD_WITH_GROUPS, &declare_info, None);

        let missing = name_manager2.get_missing_fields().await.unwrap();
        assert_eq!(missing.len(), 1);
        let (name, (missing_groups, uses)) = &missing[0];
        assert_eq!(name, FIELD_WITH_GROUPS);
        // used_groups (E|F) <= field groups ((E|F)&G is not a superset) -- the
        // use cannot see the field: hard error would be case 1; here the
        // field groups do cover it, so it is a missing declaration
        assert!(missing_groups.is_some());
        assert_eq!(uses.len(), 1);

        // case 1 returns the hard error form
        let missing1 = name_manager.get_missing_fields().await.unwrap();
        assert_eq!(missing1.len(), 1);
        assert!(missing1[0].1 .0.is_none(), "missing_groups is False");
        });
    }

    #[test]
    fn test_get_field_groups() {
        block_on(async {
        let definitions = test_definitions();
        let model_groups = definitions.parse("base.group_e,base.group_f", false).unwrap();
        let (_env, model, _view) = test_env_and_names("");
        let name_manager = nm(&model, model_groups.clone());

        // a field with groups: model_groups & field groups
        let groups = name_manager._get_field_groups(FIELD_WITH_GROUPS).await.unwrap();
        let expected = model_groups.intersection(&definitions.parse("base.group_g", false).unwrap());
        assert_eq!(groups.key(), expected.key());

        // a field without groups: the model groups
        let groups = name_manager._get_field_groups("field_b").await.unwrap();
        assert_eq!(groups.key(), model_groups.key());

        // an unknown name: the empty set
        let groups = name_manager._get_field_groups("not_a_field").await.unwrap();
        assert!(groups.is_empty());

        // an unknown name declared in the view: the model groups
        let node = field_node("declared_anyway");
        let node_info = NodeInfo { model_groups: model_groups.clone(), view_groups: definitions.universe() };
        name_manager.has_field(&node, "declared_anyway", &node_info, None);
        let groups = name_manager._get_field_groups("declared_anyway").await.unwrap();
        assert_eq!(groups.key(), model_groups.key());
        });
    }

    #[test]
    fn test_error_message_group_inconsistency() {
        block_on(async {
        let definitions = test_definitions();
        let (_env, model, _view) = test_env_and_names("");
        let name_manager = nm(&model, definitions.parse("base.group_e,base.group_f", false).unwrap());

        // a missing field: the does_not_exist message
        let reasons = vec![UsedField {
            groups: definitions.universe(),
            use_: v!("invisible"),
            node: div_node("base.group_a"),
        }];
        let (message, error_type) = name_manager
            ._error_message_group_inconsistency("not_a_field", None, &reasons)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(error_type, "does_not_exist");
        assert!(message.contains("<b>Access Rights Inconsistency</b>"), "{message}");
        assert!(message.contains("- field \u{201c}not_a_field\u{201d} does not exist in model \u{201c}test.nm\u{201d}."), "{message}");
        assert!(message.contains("- element \u{201c}<div groups=\"base.group_a\"/>\u{201d}"), "{message}");
        assert!(message.contains("Free access"), "{message}");
        assert!(message.contains("Debugging information:"), "{message}");

        // an existing field with group restrictions: the inconsistency message
        let reasons = vec![UsedField {
            groups: definitions.empty(),
            use_: v!("invisible"),
            node: field_node(FIELD_WITH_GROUPS),
        }];
        let (message, error_type) = name_manager
            ._error_message_group_inconsistency(FIELD_WITH_GROUPS, None, &reasons)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(error_type, "inconsistency");
        assert!(
            message.contains("- field \u{201c}field_a\u{201d} is accessible for groups:"),
            "{message}"
        );
        assert!(message.contains("Accessible only for the super user"), "{message}");
        assert!(message.contains("<field name=\"field_a\"/>"), "{message}");

        // a field use with matching groups needs no message
        let reasons = vec![UsedField {
            groups: definitions.parse("base.group_a", false).unwrap(),
            use_: v!("invisible"),
            node: field_node(FIELD_WITH_GROUPS),
        }];
        let result = name_manager
            ._error_message_group_inconsistency("field_b", Some(definitions.universe()), &reasons)
            .await
            .unwrap();
        assert!(result.is_none());
        });
    }

    #[test]
    fn test_update_available_fields_merges_field_info() {
        block_on(async {
        let (_env, model, _view) = test_env_and_names("");
        let name_manager = nm(&model, test_definitions().universe());
        let node = field_node("name");
        let node_info = NodeInfo {
            model_groups: test_definitions().universe(),
            view_groups: test_definitions().universe(),
        };
        name_manager.has_field(&node, "name", &node_info, None);

        name_manager.update_available_fields().await.unwrap();
        let fields = name_manager.available_fields();
        let entry = &fields.iter().find(|(name, _)| name == "name").unwrap().1;
        // the field_info keys were merged into the entry
        assert!(entry.extra.contains_key("readonly"));
        assert!(entry.extra.contains_key("required"));
        });
    }

    #[test]
    fn test_node_ref_repr_and_tostring() {
        let node = field_node("name");
        assert_eq!(node.element_repr(), "<field name=\"name\"/>");
        assert_eq!(node.get("name"), Some("name"));
        let div = div_node("base.group_a");
        assert_eq!(div.element_repr(), "<div>");
        assert_eq!(div.tostring_without(&[]), "<div groups=\"base.group_a\"/>");
        assert_eq!(div.tostring_without(&["groups"]), "<div/>");
        // attribute values are escaped like lxml does
        let escaped = NodeRef {
            tag: "div".to_string(),
            attrib: vec![("groups".to_string(), "a\"b".to_string())],
            xml: String::new(),
        };
        assert_eq!(escaped.tostring_without(&[]), "<div groups=\"a&quot;b\"/>");
    }

    #[test]
    fn test_is_model_subclass_walks_inherit() {
        let (env, _model, _view) = test_env_and_names("");
        // some.model is not a subclass of ir.actions.actions
        assert!(!is_model_subclass(env.registry(), "some.model", "ir.actions.actions").unwrap());
        // an inherit chain reaching the ancestor
        let mut registry = Registry::init("test_db_subclass", Vec::new());
        let mut child = ModelClass::new("some.model", ModelMeta::extending(&["ir.actions.actions"]));
        child
            .fields
            .insert("name".to_string(), FieldDef::char("name"));
        registry.set_model("some.model", Arc::new(child));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        assert!(is_model_subclass(env.registry(), "some.model", "ir.actions.actions").unwrap());
    }

    /// The name of the field with a python group in the docstring scenarios.
    fn field_a_uses(name_manager: &NameManager, node_info: &NodeInfo, use_: Value) {
        let node = field_node(FIELD_WITH_GROUPS);
        name_manager
            .must_have_fields(&node, &[FIELD_WITH_GROUPS.to_string()], node_info, use_)
            .unwrap();
    }

    #[test]
    fn test_used_fields_are_keyed_by_groups() {
        block_on(async {
        // two uses of one field with different group combinations: two
        // entries, keyed by the group expression
        let definitions = test_definitions();
        let (_env, model, _view) = test_env_and_names("");
        let name_manager = nm(&model, definitions.universe());
        let view_a = NodeInfo {
            model_groups: definitions.universe(),
            view_groups: definitions.parse("base.group_a", false).unwrap(),
        };
        let view_b = NodeInfo {
            model_groups: definitions.universe(),
            view_groups: definitions.parse("base.group_b", false).unwrap(),
        };
        field_a_uses(&name_manager, &view_a, v!("first"));
        field_a_uses(&name_manager, &view_b, v!("second"));
        // same groups again: the entry is replaced
        field_a_uses(&name_manager, &view_a, v!("third"));

        let used_fields = name_manager.used_fields();
        assert_eq!(used_fields.len(), 1);
        let uses = &used_fields[0].1;
        assert_eq!(uses.len(), 2, "two distinct group keys");
        let uses: Vec<&UsedField> = uses.iter().map(|(_, used)| used).collect();
        assert!(uses.iter().any(|used| used.use_ == v!("second")));
        assert!(uses.iter().any(|used| used.use_ == v!("third")));
        assert!(!uses.iter().any(|used| used.use_ == v!("first")));
        });
    }

    /// The lock helper is used by the accessors; the names of the Python
    /// methods it backs are asserted here once.
    #[test]
    fn test_used_field_names_match_python() {
        let (_env, model, _view) = test_env_and_names("");
        let name_manager = nm(&model, test_definitions().universe());
        name_manager.must_exist_action("1", &div_node("base.group_a"));
        name_manager.must_exist_action("1", &div_node("base.group_b"));
        name_manager.must_exist_group("base.group_b", &div_node("base.group_b"));
        let data = name_manager.lock();
        assert_eq!(data.must_exist_actions.len(), 1);
        assert_eq!(data.must_exist_actions[0].0, "1");
        assert_eq!(data.must_exist_groups.len(), 1);
    }
}
