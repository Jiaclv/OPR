//! Port of `odoo/tests/form.py` (unit: tests-form): the server-side form view
//! implementation (partial) used by server-side tests.
//!
//! Python drives the form through a dynamic attribute protocol (`form.name`,
//! `form.name = 'x'`, `form.line_ids.new()`); Rust has no dynamic attributes,
//! so the protocol maps onto explicit methods (see the status file,
//! Deviations):
//!
//! | Python                        | here                                    |
//! |-------------------------------|-----------------------------------------|
//! | `form.partner_id`             | [`Form::get`] (scalars, recordsets, proxies) |
//! | `form.name = 'x'`             | [`Form::set`] / [`Form::set_in`]         |
//! | `form.line_ids` (one2many)    | [`Form::recs`] -> [`O2MProxy`]           |
//! | `form.group_ids` (many2many)  | [`Form::m2m`] -> [`M2MProxy`]            |
//! | `with Form(rec) as f: ...`    | build the form, then `exit(false)` / `exit_in(...)` |
//! | `f.order_line.new()` / `.edit(i)` | [`O2MProxy::new`] / [`O2MProxy::edit`] |
//! | `f.order_line.remove(index=0)`| [`O2MProxy::remove`]                     |
//!
//! The overrides of `O2MForm` (its `_get_modifier`, `_get_eval_context`,
//! `_get_onchange_values`, `_get_save_values` and `save`) live on the same
//! [`Form`] type, guarded by its `o2m` context: the sub-form methods taking a
//! `parents: &[&Form]` chain are the `O2MForm` behaviour, the plain ones the
//! inherited `Form` behaviour.

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;

use chrono::Local;
use indexmap::IndexMap;
use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::{ContextReplace, Records};
use odoo_tools::safe_eval::ast::{EvalMode, Expr, UnaryOpKind};
use odoo_tools::safe_eval::{compile_codeobj, const_eval, safe_eval};
use odoo_tools::xml_utils::xpath;
use odoo_tools::xml_utils::{serialize, XmlTree, XmlNode};
use sxd_xpath::Value as XPathValue;

// The submodules live in the `form/` directory; explicit paths keep the
// resolution local to this file whatever crate includes it.
#[path = "form/dotter.rs"]
pub mod dotter;
#[path = "form/x2m.rs"]
pub mod x2m;

pub use dotter::{Dotter, DotterValue};
pub use x2m::{command_triple, M2MValue, O2MValue, UpdateDict, UpdateValue, X2MKey, X2MValue};

/// `MODIFIER_ALIASES` (form.py:24): the shorthand the view archs use for
/// literal booleans. Python returns the expression unchanged when it is not
/// aliased; the port returns the input reference itself.
pub fn modifier_alias<'a>(expr: &'a str) -> &'a str {
    match expr {
        "1" => "True",
        "0" => "False",
        _ => expr,
    }
}

// ---------------------------------------------------------------------------
// view data
// ---------------------------------------------------------------------------

/// One entry of `self._view['fields']` (form.py:129): the field info dict of
/// `_models_info`, plus the `edition_view` `_process_view` attaches to
/// one2many fields (form.py:253).
///
/// Python stores the edition view inside the field info dict; the port keeps
/// it in this typed wrapper because a `Value` cannot carry a view object.
#[derive(Clone)]
pub struct FieldViewInfo {
    /// The field info dict (its `type`, `relation`, `relation_field`,
    /// `invisible`... keys).
    pub info: Object,
    /// `field_info['edition_view']`: the view used to edit the lines of a
    /// one2many field.
    pub edition_view: Option<Arc<ViewInfo>>,
}

impl FieldViewInfo {
    /// A field info without edition view (`dict(field_infos.get(name) or ...)`).
    pub fn of(info: Object) -> FieldViewInfo {
        FieldViewInfo { info, edition_view: None }
    }

    /// `field_info['type']` (empty when the info has no type - Python's
    /// `{'type': None}` placeholder).
    pub fn field_type(&self) -> &str {
        self.info.get("type").and_then(Value::as_str).unwrap_or_default()
    }
}

impl fmt::Debug for FieldViewInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FieldViewInfo")
            .field("info", &self.info)
            .field("edition_view", &self.edition_view.as_ref().map(|_| "..."))
            .finish()
    }
}

/// `self._view` (form.py:129): the processed form view.
pub struct ViewInfo {
    /// `view['tree']`: the view architecture. Python keeps the parsed lxml
    /// tree; the port keeps the serialized architecture and re-parses it on
    /// demand (see [`ViewInfo::parse_tree`] and the status file, Deviations).
    pub arch: String,
    /// `view['fields']`: `{field_name: field_info}`.
    pub fields: IndexMap<String, FieldViewInfo>,
    /// `view['fields_spec']`: the `web_read`/`web_save` specification.
    pub fields_spec: Object,
    /// `view['modifiers']`: `{field_name: {modifier: expression}}`.
    pub modifiers: IndexMap<String, Object>,
    /// `view['contexts']`: `{field_name: field_context_str}`.
    pub contexts: IndexMap<String, String>,
    /// `view['onchange']`: the onchange spec of the model.
    pub onchange: Object,
    /// The sub-view trees grafted into the architecture by
    /// `_get_one2many_edition_view` (`node.append(subnode)`, form.py:301):
    /// their arenas hold the grafted nodes, so they live as long as this view.
    /// Never read: it exists to keep the nodes of `arch` alive.
    #[allow(dead_code)]
    keep_alive: Vec<XmlTree>,
}

impl ViewInfo {
    /// `view['tree']`, re-parsed on demand (lxml trees cannot be stored in a
    /// Rust struct next to their arena).
    pub fn parse_tree(&self) -> OdooResult<XmlTree> {
        XmlTree::parse_str(&self.arch)
    }
}

impl fmt::Debug for ViewInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ViewInfo")
            .field("arch", &self.arch)
            .field("fields", &self.fields.keys().collect::<Vec<_>>())
            .finish()
    }
}

/// The `o2m` context of a [`Form`]: the `_proxy`/`_index` attributes an
/// `O2MForm` carries (form.py:651). A plain `Form` has none.
#[derive(Clone, Debug)]
pub struct O2MSelfContext {
    /// `_proxy._field`: the name of the one2many field in the owner form.
    pub field: String,
    /// `_proxy._field_info`: the field info in the owner's view.
    pub field_info: FieldViewInfo,
    /// `_index`: the index of the line being edited; `None` when creating a
    /// new line.
    pub index: Option<usize>,
}

/// The `view` argument of `Form.__init__` (form.py:106):
/// `None | int | str | BaseModel`.
#[derive(Clone, Debug)]
pub enum ViewArg {
    /// No view: the default form view of the model (`view=None`).
    None,
    /// The id of the view (`view=int`); a falsy id means the default view.
    Id(Value),
    /// The xmlid of the view (`view='module.xml_id'`).
    XmlId(String),
    /// An `ir.ui.view` record (`view=a_view_record`).
    Record(Records),
}

impl From<i64> for ViewArg {
    fn from(id: i64) -> ViewArg {
        ViewArg::Id(Value::Int(id))
    }
}

impl From<&str> for ViewArg {
    fn from(xid: &str) -> ViewArg {
        ViewArg::XmlId(xid.to_string())
    }
}

/// The `value` argument of `__setitem__` (form.py:363): a dynamic value, or a
/// recordset for the relational fields.
pub enum SetValue {
    /// A dynamic value (a scalar, or an id value).
    Value(Value),
    /// A recordset (for a many2one / many2many field).
    Records(Records),
}

impl From<Value> for SetValue {
    fn from(value: Value) -> SetValue {
        SetValue::Value(value)
    }
}

impl From<bool> for SetValue {
    fn from(value: bool) -> SetValue {
        SetValue::Value(Value::from(value))
    }
}

impl From<i64> for SetValue {
    fn from(value: i64) -> SetValue {
        SetValue::Value(Value::from(value))
    }
}

impl From<f64> for SetValue {
    fn from(value: f64) -> SetValue {
        SetValue::Value(Value::from(value))
    }
}

impl From<&str> for SetValue {
    fn from(value: &str) -> SetValue {
        SetValue::Value(Value::from(value))
    }
}

impl From<String> for SetValue {
    fn from(value: String) -> SetValue {
        SetValue::Value(Value::from(value))
    }
}

impl From<Records> for SetValue {
    fn from(records: Records) -> SetValue {
        SetValue::Records(records)
    }
}

impl SetValue {
    /// The dynamic value; a recordset cannot travel in a `Value` (the port
    /// refuses where Python would store the recordset object itself).
    fn into_value(self) -> OdooResult<Value> {
        match self {
            SetValue::Value(value) => Ok(value),
            SetValue::Records(records) => Err(OdooError::internal(format!(
                "expected a dynamic value, got the recordset {records}"
            ))),
        }
    }

    /// The recordset; anything else is refused with the message the m2m
    /// `set`/`add` assertions carry (form.py:958).
    fn into_records(self, field_info: &FieldViewInfo) -> OdooResult<Records> {
        match self {
            SetValue::Records(records) => Ok(records),
            SetValue::Value(value) => Err(OdooError::internal(format!(
                "trying to assign a {} object to a {:?} field",
                value.type_name(),
                field_info.info.get("relation").and_then(Value::as_str).unwrap_or_default(),
            ))),
        }
    }
}

/// The result of `__getattr__` (form.py:344): the value of a field, whose
/// shape depends on the field type.
#[derive(Debug)]
pub enum AttrValue {
    /// A plain dynamic value (any non-relational field).
    Value(Value),
    /// A many2one: the comodel record browsed on the current value
    /// (`Model.browse(value)`, form.py:356).
    Records(Records),
    /// A one2many: the sub-form proxy (form.py:358).
    O2M(O2MProxy),
    /// A many2many: the sequence proxy (form.py:360).
    M2M(M2MProxy),
}

// ---------------------------------------------------------------------------
// Form
// ---------------------------------------------------------------------------

/// Server-side form view implementation (partial) (form.py:27).
///
/// Implements much of the "form view" manipulation flow, such that server-side
/// tests can more properly reflect the behaviour which would be observed when
/// manipulating the interface:
///
/// * call the relevant onchanges on "creation";
/// * call the relevant onchanges on setting fields;
/// * properly handle defaults & onchanges around x2many fields.
///
/// `record` is an empty or singleton recordset: an empty recordset puts the
/// view in "creation" mode from default values, while a singleton puts it in
/// "edit" mode and only loads the view's data.
pub struct Form {
    /// `_record`: the empty or singleton recordset the form edits.
    record: Records,
    /// `_env`: the environment of the record.
    env: Environment,
    /// `_models_info`: `{model_name: {'fields': {field_name: field_info}}}`
    /// (form.py:124).
    models_info: Object,
    /// `_view`: the processed view.
    view: Arc<ViewInfo>,
    /// `_values`: the values of the fields, with their changed markers.
    values: UpdateDict,
    /// `_proxy`/`_index`: set when this form is an `O2MForm` (form.py:651).
    o2m: Option<O2MSelfContext>,
}

impl fmt::Display for Form {
    /// `__str__` (form.py:318): `f"<{type(self).__name__} {self._record}>"`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = if self.o2m.is_some() { "O2MForm" } else { "Form" };
        write!(f, "<{name} {}>", self.record)
    }
}

impl Form {
    /// `Form(record, view=None)` (form.py:106).
    pub async fn new(record: &Records, view: ViewArg) -> OdooResult<Form> {
        // assert isinstance(record, BaseModel): always true of a `Records`
        if record.len() > 1 {
            return Err(OdooError::internal(format!(
                "assert len(record) <= 1: got {} records ({record})",
                record.len(),
            )));
        }
        let env = record.env().clone();

        // determine view and process it
        let view_id = match view {
            ViewArg::None => v!(false),
            ViewArg::Id(id) => id,
            ViewArg::XmlId(xid) => match env.ref_(&xid, true).await? {
                Some(view_record) => record_id_value(&view_record)?,
                None => v!(false),
            },
            ViewArg::Record(view_record) => {
                if view_record.model_name() != "ir.ui.view" {
                    return Err(OdooError::internal(format!(
                        "the view parameter must be a view id, xid or record, got {view_record}"
                    )));
                }
                record_id_value(&view_record)?
            }
        };

        // views = record.get_views([(view_id, 'form')])
        let views = ret_value(
            record
                .call(
                    "get_views",
                    &[Value::Array(vec![Value::Array(vec![view_id, v!("form")])])],
                    &Object::new(),
                )
                .await?,
        )?;
        let models_info = views.get("models").and_then(Value::as_object).cloned().unwrap_or_default();
        let arch = views
            .get("views")
            .and_then(Value::as_object)
            .and_then(|v| v.get("form"))
            .and_then(Value::as_object)
            .and_then(|v| v.get("arch"))
            .and_then(Value::as_str)
            .ok_or_else(|| OdooError::internal("get_views() did not return the form view arch"))?
            .to_string();

        let mut form = Form {
            record: record.clone(),
            env,
            models_info,
            view: Arc::new(ViewInfo {
                arch: String::new(),
                fields: IndexMap::new(),
                fields_spec: Object::new(),
                modifiers: IndexMap::new(),
                contexts: IndexMap::new(),
                onchange: Object::new(),
                keep_alive: Vec::new(),
            }),
            values: UpdateDict::new(),
            o2m: None,
        };
        form.view = Arc::new(Form::process_view(&form.env, &mut form.models_info, &arch, record, 2).await?);

        // determine record values
        if record.is_empty() {
            form.init_from_defaults(&[]).await?;
        } else {
            form.init_from_record(&[]).await?;
        }
        Ok(form)
    }

    /// `Form.from_action(env, action)` (form.py:146): build the form for the
    /// record a window action opens.
    pub async fn from_action(env: &Environment, action: &Object) -> OdooResult<Form> {
        let action_type = action.get("type").and_then(Value::as_str).unwrap_or_default();
        if action_type != "ir.actions.act_window" {
            return Err(OdooError::internal(format!(
                "only window actions are valid, got {action_type}"
            )));
        }
        // ensure the first-requested view is a form view
        let view_id = match action.get("views").filter(|v| v.is_truthy()) {
            Some(views) => {
                let views = views
                    .as_slice()
                    .ok_or_else(|| OdooError::internal("action['views'] is not a list"))?;
                let first = views
                    .first()
                    .and_then(Value::as_slice)
                    .ok_or_else(|| OdooError::internal("action['views'][0] is not a pair"))?;
                let view_type = first.get(1).and_then(Value::as_str).unwrap_or_default();
                if view_type != "form" {
                    return Err(OdooError::internal(format!(
                        "the actions dict should have a form as first view, got {view_type}"
                    )));
                }
                first.first().cloned().unwrap_or(v!(false))
            }
            None => {
                let view_mode = action.get("view_mode").and_then(Value::as_str).unwrap_or_default().to_string();
                if !view_mode.starts_with("form") {
                    return Err(OdooError::internal(format!(
                        "The actions dict should have a form first view mode, got {view_mode}"
                    )));
                }
                let view_id = action.get("view_id").cloned().unwrap_or(v!(false));
                if view_id.is_truthy() && view_mode.contains(',') {
                    return Err(OdooError::internal(format!(
                        "A `view_id` is only valid if the action has a single `view_mode`, got {view_mode}"
                    )));
                }
                view_id
            }
        };
        let mut context = action.get("context").cloned().unwrap_or_else(|| v!({}));
        // if isinstance(context, str): context = ast.literal_eval(context)
        if let Some(context_str) = context.as_str() {
            context = const_eval(context_str)?;
        }
        let context = context.as_object().cloned().unwrap_or_default();
        let res_model = action
            .get("res_model")
            .and_then(Value::as_str)
            .ok_or_else(|| OdooError::internal("KeyError: 'res_model'"))?
            .to_string();
        // record = env[action['res_model']].with_context(context).browse(action.get('res_id'))
        let res_id = action.get("res_id").cloned().unwrap_or(null);
        let ids = match res_id.as_i64() {
            // `browse(0)`/`browse(False)`/`browse(None)` give an empty recordset
            Some(id) if id != 0 => vec![Id::Db(id)],
            _ => Vec::new(),
        };
        let record = env.model(&res_model).with_context(ContextReplace(context)).browse(ids);
        Form::new(&record, ViewArg::Id(view_id)).await
    }

    /// `O2MForm(proxy, index=None)` (form.py:648): a sub-form editing one
    /// line of the one2many field `field_name` of `owner`. `owner_parents` is
    /// the chain of enclosing forms of `owner`, immediate parent last; the
    /// sub-form methods consult it through their overrides.
    ///
    /// This is [`O2MProxy::new`] / [`O2MProxy::edit`] once the proxy exists;
    /// the port keeps it as an associated function for clarity.
    pub async fn o2m_form(
        owner: &Form,
        owner_parents: &[&Form],
        field_name: &str,
        index: Option<usize>,
    ) -> OdooResult<Form> {
        let proxy = O2MProxy::new(owner, field_name)?;
        let model = proxy.model(owner, owner_parents)?;
        let field_info = proxy.field_info.clone();
        let edition_view = field_info
            .edition_view
            .clone()
            .ok_or_else(|| OdooError::internal(format!("KeyError: 'edition_view' for {field_name:?}")))?;
        let mut form = Form {
            record: model.clone(),
            env: model.env().clone(),
            models_info: owner.models_info.clone(),
            view: edition_view,
            values: UpdateDict::new(),
            o2m: Some(O2MSelfContext {
                field: field_name.to_string(),
                field_info,
                index,
            }),
        };
        match index {
            None => {
                // the new form's chain: the owner and its own parents
                let mut parents: Vec<&Form> = owner_parents.to_vec();
                parents.push(owner);
                form.init_from_defaults(&parents).await?;
            }
            Some(index) => {
                // vals = proxy._records[index]
                let records = proxy.records(owner)?;
                let vals = records.get(index).cloned().ok_or_else(|| {
                    OdooError::internal(format!("IndexError: list index out of range ({index})"))
                })?;
                form.values.update_from(&vals);
                if let Some(id_value) = vals.get("id").map(UpdateValue::to_plain_value).filter(Value::is_truthy) {
                    let id = Id::from_value(&id_value)?;
                    // `model.browse(id)`: a falsy id browses to an empty recordset
                    form.record = if id.is_truthy() {
                        model.browse(vec![id])
                    } else {
                        model.browse(())
                    };
                }
            }
        }
        Ok(form)
    }

    //
    // View processing (_process_view)
    //

    /// `_process_view(self, tree, model, level=2)` (form.py:170), taking the
    /// serialized architecture. Post-processes to augment the view_get with:
    /// * an id field (may not be present if not in the view but needed)
    /// * pre-processed modifiers
    /// * pre-processed onchanges list
    async fn process_view(
        env: &Environment,
        models_info: &mut Object,
        arch: &str,
        model: &Records,
        level: i64,
    ) -> OdooResult<ViewInfo> {
        let tree = XmlTree::parse_str(arch)?;
        let Some(root) = tree.root_element() else {
            return Err(OdooError::internal("empty view architecture"));
        };
        Form::process_view_tree(env, models_info, root, model, level).await
    }

    /// `_process_view` over a parsed tree; the recursive worker behind
    /// [`Form::process_view`].
    async fn process_view_tree(
        env: &Environment,
        models_info: &mut Object,
        root: XmlNode<'_>,
        model: &Records,
        level: i64,
    ) -> OdooResult<ViewInfo> {
        let mut keep_alive: Vec<XmlTree> = Vec::new();
        let mut fields: IndexMap<String, FieldViewInfo> = IndexMap::new();
        fields.insert("id".to_string(), FieldViewInfo::of(vals! {"type": "id"}));
        let mut fields_spec = Object::new();
        let mut modifiers: IndexMap<String, Object> = IndexMap::new();
        modifiers.insert("id".to_string(), vals! {"required": "False", "readonly": "True"});
        let mut contexts: IndexMap<String, String> = IndexMap::new();
        // retrieve <field> nodes at the current level
        let flevel = match xpath::evaluate(root, "count(ancestor::field)", &[])? {
            XPathValue::Number(n) => n as i64,
            _ => 0,
        };
        let mut daterange_field_names: Vec<(Option<String>, String)> = Vec::new();
        let field_infos = models_info
            .get(model.model_name())
            .and_then(Value::as_object)
            .and_then(|m| m.get("fields"))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();

        let path = format!(".//field[count(ancestor::field) = {flevel}]");
        for node in xpath::xpath_elements(root, &path, &[])? {
            let Some(field_name) = node.get("name").map(str::to_string) else {
                return Err(OdooError::internal("field node without a name attribute in the view"));
            };

            // add field_info into fields; copy it as it is altered below, and
            // the same model may appear in other (sub)views at another level
            let mut field_info = field_infos
                .get(&field_name)
                .filter(|v| v.is_truthy())
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_else(|| vals! {"type": null});
            fields_spec.insert(field_name.clone(), v!({}));

            // determine modifiers
            let mut field_modifiers = Object::new();
            for attr in ["required", "readonly", "invisible", "column_invisible"] {
                // use python field attribute as default value
                let default = if attr == "required" || attr == "readonly" {
                    field_info.get(attr).cloned().unwrap_or(v!(false))
                } else {
                    v!(false)
                };
                let expr = node.get(attr).map(str::to_string).unwrap_or_else(|| default.to_string());
                field_modifiers.insert(attr.to_string(), v!(modifier_alias(&expr)));
            }

            // Combine the field modifiers with its ancestor modifiers with an
            // OR: A field is invisible if its own invisible modifier is True OR
            // if one of its ancestor invisible modifier is True
            let ancestors = xpath::xpath_elements(
                node,
                &format!("ancestor::*[@invisible][count(ancestor::field) = {flevel}]"),
                &[],
            )?;
            for ancestor in ancestors {
                let expr = ancestor.get("invisible").unwrap_or_default().to_string();
                let current = field_modifiers
                    .get("invisible")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                if expr == "True" || current == "True" {
                    field_modifiers.insert("invisible".to_string(), v!("True"));
                }
                let current = field_modifiers
                    .get("invisible")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                if expr == "False" {
                    // keep the current expression
                } else if current == "False" {
                    field_modifiers.insert("invisible".to_string(), Value::from(expr.as_str()));
                } else {
                    field_modifiers
                        .insert("invisible".to_string(), v!(format!("({expr}) or ({current})")));
                }
            }

            // merge field_modifiers into modifiers[field_name]
            if let Some(previous) = modifiers.get(&field_name) {
                // The field is several times in the view, combine the modifier
                // expression with an AND: a field is X if all occurences of the
                // field in the view are X.
                for (modifier, expr_value) in previous {
                    let expr = expr_value.as_str().unwrap_or_default().to_string();
                    let current = field_modifiers
                        .get(modifier)
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    if expr == "False" || current == "False" {
                        field_modifiers.insert(modifier.clone(), v!("False"));
                    }
                    let current = field_modifiers
                        .get(modifier)
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    if expr == "True" {
                        // keep field_modifiers[modifier]
                    } else if current == "True" {
                        field_modifiers.insert(modifier.clone(), Value::from(expr.as_str()));
                    } else {
                        field_modifiers
                            .insert(modifier.clone(), v!(format!("({expr}) and ({current})")));
                    }
                }
            }
            modifiers.insert(field_name.clone(), field_modifiers.clone());

            // determine context
            if let Some(ctx) = node.get("context").filter(|ctx| !ctx.is_empty()) {
                contexts.insert(field_name.clone(), ctx.to_string());
                if let Some(field_spec) = fields_spec.get_mut(&field_name) {
                    field_spec.insert("context".to_string(), Value::Object(get_static_context(ctx)?));
                }
            }

            // FIXME: better widgets support
            // NOTE: selection breaks because of m2o widget=selection
            match node.get("widget") {
                Some("many2many") => {
                    field_info.insert("type".to_string(), v!(node.get("widget").expect("checked above")));
                }
                Some("daterange") => {
                    let options = const_eval(node.get("options").unwrap_or("{}"))?;
                    let related_field = options
                        .get("start_date_field")
                        .filter(|v| v.is_truthy())
                        .or_else(|| options.get("end_date_field").filter(|v| v.is_truthy()))
                        .cloned();
                    // Deviation: Python keys `daterange_field_names` with the
                    // raw value (possibly `None` or a non-string); the port
                    // keeps string keys and skips the unusable ones.
                    let related_field = related_field.and_then(|v| v.as_str().map(str::to_string));
                    daterange_field_names.push((related_field, field_name.clone()));
                }
                _ => {}
            }

            // determine subview to use for edition
            let ty = field_info.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
            if ty == "one2many" {
                if level != 0 {
                    field_info.insert(
                        "invisible".to_string(),
                        field_modifiers.get("invisible").cloned().unwrap_or(null),
                    );
                    let (edition_view, extra_trees) =
                        Form::get_one2many_edition_view(env, models_info, node, &field_info, level).await?;
                    keep_alive.extend(extra_trees);
                    if let Some(field_spec) = fields_spec.get_mut(&field_name) {
                        field_spec.insert("fields".to_string(), Value::Object(edition_view.fields_spec.clone()));
                    }
                    fields.insert(
                        field_name,
                        FieldViewInfo { info: field_info, edition_view: Some(Arc::new(edition_view)) },
                    );
                    continue;
                } else {
                    // this trick enables the following invariant: every one2many
                    // field has some 'edition_view' in its info dict
                    field_info.insert("type".to_string(), v!("many2many"));
                }
            }
            fields.insert(field_name, FieldViewInfo::of(field_info));
        }

        for (related_field, start_field) in daterange_field_names {
            let Some(related_field) = related_field else {
                continue;
            };
            // If the field doesn't exist in the view add it implicitly
            if !modifiers.contains_key(&related_field) {
                let field_info = field_infos
                    .get(&related_field)
                    .filter(|v| v.is_truthy())
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_else(|| vals! {"type": null});
                fields.insert(related_field.clone(), FieldViewInfo::of(field_info.clone()));
                fields_spec.insert(related_field.clone(), v!({}));
                let mut mods = Object::new();
                mods.insert("required".to_string(), field_info.get("required").cloned().unwrap_or(v!(false)));
                mods.insert("readonly".to_string(), field_info.get("readonly").cloned().unwrap_or(v!(false)));
                modifiers.insert(related_field.clone(), mods);
            }
            let invisible = match modifiers.get(&start_field) {
                Some(mods) => mods.get("invisible").cloned().unwrap_or(v!(false)),
                None => return Err(OdooError::internal(format!("KeyError: {start_field:?}"))),
            };
            if let Some(mods) = modifiers.get_mut(&related_field) {
                mods.insert("invisible".to_string(), invisible);
            }
        }

        let arch = serialize::tostring(&root)?;
        let ret = model
            .call("_onchange_spec", &[v!({"arch": arch.as_str()})], &Object::new())
            .await?;
        let onchange = ret_value(ret)?
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("_onchange_spec did not return a dict"))?;
        Ok(ViewInfo {
            arch,
            fields,
            fields_spec,
            modifiers,
            contexts,
            onchange,
            keep_alive,
        })
    }

    /// `_get_one2many_edition_view(self, field_info, node, level)` (form.py:282):
    /// return a suitable view for editing records into a one2many field.
    ///
    /// Returns the view and the trees it parsed: `node.append(subnode)` grafts
    /// their nodes into the parent architecture, so the arenas must outlive it
    /// (the port keeps them in [`ViewInfo::keep_alive`]).
    async fn get_one2many_edition_view(
        env: &Environment,
        models_info: &mut Object,
        node: XmlNode<'_>,
        field_info: &Object,
        level: i64,
    ) -> OdooResult<(ViewInfo, Vec<XmlTree>)> {
        let relation = field_info
            .get("relation")
            .and_then(Value::as_str)
            .ok_or_else(|| OdooError::internal("KeyError: 'relation'"))?
            .to_string();
        let submodel = env.model(&relation);

        // by simplicity, ensure we always have tree and form views
        //
        // The grafted sub-views are stored by index into `keep_alive`: their
        // handles borrow the `XmlTree`s, which cannot be pushed while such a
        // borrow is live.
        enum SubView<'d> {
            /// a node of the parent tree (a pre-existing subview, or an empty view)
            Node(XmlNode<'d>),
            /// the root of a grafted sub-tree, by index into `keep_alive`
            Kept(usize),
        }
        let mut views: IndexMap<String, SubView<'_>> = IndexMap::new();
        for view_node in xpath::xpath_elements(node, "./*[descendant::field]", &[])? {
            if let Some(tag) = view_node.tag() {
                views.insert(tag, SubView::Node(view_node));
            }
        }
        let invisible_is_true = field_info.get("invisible").and_then(Value::as_str) == Some("True");
        let mut keep_alive: Vec<XmlTree> = Vec::new();
        for view_type in ["list", "form"] {
            if views.contains_key(view_type) {
                continue;
            }
            if invisible_is_true {
                // add an empty view (a detached element, like etree.Element)
                let empty = node
                    .document()
                    .create_element(sxd_document::QName::new(view_type));
                views.insert(view_type.to_string(), SubView::Node(XmlNode::Element(empty)));
                continue;
            }
            // refs = self._env['ir.ui.view']._get_view_refs(node)
            let refs: Object = get_view_refs(node);
            // subviews = submodel.with_context(**refs).get_views([(None, view_type)])
            let subviews = ret_value(
                submodel
                    .with_context(refs)
                    .call(
                        "get_views",
                        &[Value::Array(vec![Value::Array(vec![null, v!(view_type)])])],
                        &Object::new(),
                    )
                    .await?,
            )?;
            let sub_arch = subviews
                .get("views")
                .and_then(Value::as_object)
                .and_then(|v| v.get(view_type))
                .and_then(Value::as_object)
                .and_then(|v| v.get("arch"))
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    OdooError::internal(format!("get_views() did not return the {view_type} view arch"))
                })?
                .to_string();
            let sub_tree = XmlTree::parse_str(&sub_arch)?;
            keep_alive.push(sub_tree);
            let index = keep_alive.len() - 1;
            // graft the sub-view into the parent tree, like the Python
            // `node.append(subnode)` — it is part of the parent's architecture
            // from now on (the onchange spec is serialized from it)
            let subnode = keep_alive[index]
                .root_element()
                .ok_or_else(|| OdooError::internal("empty sub-view architecture"))?;
            node.append(subnode);
            views.insert(view_type.to_string(), SubView::Kept(index));
            // merge the sub-views' field infos into _models_info
            if let Some(sub_models) = subviews.get("models").and_then(Value::as_object) {
                for (model_name, value) in sub_models {
                    let model_info = models_info.entry(model_name.clone()).or_insert_with(|| v!({}));
                    if let Value::Object(model_info) = model_info {
                        if !model_info.contains_key("fields") {
                            model_info.insert("fields".to_string(), v!({}));
                        }
                        if let Some(Value::Object(fields_map)) = model_info.get_mut("fields") {
                            if let Some(value_fields) = value.get("fields").and_then(Value::as_object) {
                                for (fname, finfo) in value_fields {
                                    fields_map.insert(fname.clone(), finfo.clone());
                                }
                            }
                        }
                    }
                }
            }
        }

        // pick the first editable subview
        let mode = node.get("mode").unwrap_or("list").to_string();
        let Some(first_mode) = mode.split(',').find(|vtype| *vtype != "form") else {
            return Err(OdooError::internal(format!(
                "StopIteration: no non-form view mode in {mode:?}"
            )));
        };
        let editable_list = views.get("list").map_or(false, |n| match n {
            SubView::Node(n) => n.get("editable").map_or(false, |s| !s.is_empty()),
            SubView::Kept(index) => keep_alive[*index]
                .root_element()
                .and_then(|n| n.get("editable").map(|s| !s.is_empty()))
                .unwrap_or(false),
        });
        let view_type = if !(first_mode == "list" && editable_list) { "form" } else { first_mode };
        let view_node = match views.get(view_type) {
            Some(SubView::Node(node)) => *node,
            Some(SubView::Kept(index)) => {
                keep_alive[*index]
                    .root_element()
                    .ok_or_else(|| OdooError::internal("empty sub-view architecture"))?
            }
            None => return Err(OdooError::internal(format!("KeyError: {view_type:?}"))),
        };

        // don't recursively process o2ms in o2ms
        let view_info =
            Box::pin(Form::process_view_tree(env, models_info, view_node, &submodel, level - 1)).await?;
        Ok((view_info, keep_alive))
    }

    //
    // Initialization of the values
    //

    /// `_init_from_record` (form.py:321): initialize the form for an existing
    /// record.
    async fn init_from_record(&mut self, _parents: &[&Form]) -> OdooResult<()> {
        let id = self.record.id()?;
        if !id.is_truthy() {
            return Err(OdooError::internal("editing unstored records is not supported"));
        }
        self.values.clear();

        // [record_values] = self._record.web_read(self._view['fields_spec'])
        let spec = self.view.fields_spec.clone();
        let ret = self
            .record
            .call("web_read", &[Value::Object(spec)], &Object::new())
            .await?;
        let record_values = single_object(ret_value(ret)?)?;
        self.env.flush_all().await?;
        self.env.transaction().clear().await;

        let values = convert_read_to_form(&record_values, &self.view.fields)?;
        self.values.update_from(&values);
        Ok(())
    }

    /// `_init_from_defaults` (form.py:333): initialize the form for a new
    /// record.
    async fn init_from_defaults(&mut self, parents: &[&Form]) -> OdooResult<()> {
        // vals['id'] = False - a plain assignment, not marked changed
        self.values.insert("id", UpdateValue::Value(v!(false)));

        // call onchange with no field; this retrieves default values, applies
        // onchanges and return the result
        self.perform_onchange_in(parents, None).await?;
        // mark all fields as modified
        self.values.mark_changed_iter(self.view.fields.keys().cloned());
        Ok(())
    }

    //
    // The attribute protocol (__getattr__ / __setattr__)
    //

    /// `__getattr__` / `__getitem__` (form.py:344): the current value of the
    /// given field. A many2one browses its comodel, a one2many/many2many
    /// returns its proxy, anything else the plain value.
    pub fn get(&self, field_name: &str) -> OdooResult<AttrValue> {
        let field_info = self
            .view
            .fields
            .get(field_name)
            .ok_or_else(|| OdooError::internal(format!("{field_name:?} was not found in the view")))?;
        let value = self.values.get_value(field_name)?.clone();
        match field_info.field_type() {
            "many2one" => {
                let relation = field_info
                    .info
                    .get("relation")
                    .and_then(Value::as_str)
                    .ok_or_else(|| OdooError::internal("KeyError: 'relation'"))?
                    .to_string();
                let model = self.env.model(&relation);
                let raw = match &value {
                    UpdateValue::Value(value) => value.clone(),
                    other => {
                        return Err(OdooError::internal(format!(
                            "expected an id value for {field_name:?}, got {other}"
                        )))
                    }
                };
                Ok(AttrValue::Records(browse_id_value(&model, &raw)?))
            }
            "one2many" => Ok(AttrValue::O2M(O2MProxy::new(self, field_name)?)),
            "many2many" => Ok(AttrValue::M2M(M2MProxy::new(self, field_name)?)),
            _ => Ok(AttrValue::Value(value.to_plain_value())),
        }
    }

    /// The scalar value of a field - the `AttrValue::Value` arm of
    /// [`Form::get`]. Relational fields are refused (use `get`, `recs` or
    /// `m2m`).
    pub fn get_value(&self, field_name: &str) -> OdooResult<Value> {
        match self.get(field_name)? {
            AttrValue::Value(value) => Ok(value),
            _ => Err(OdooError::internal(format!(
                "{field_name:?} does not hold a plain value; use Form::get for it"
            ))),
        }
    }

    /// `form.line_ids` for a one2many field: the [`O2MProxy`] editing the
    /// lines of the field.
    pub fn recs(&self, field_name: &str) -> OdooResult<O2MProxy> {
        match self.get(field_name)? {
            AttrValue::O2M(proxy) => Ok(proxy),
            _ => Err(OdooError::internal(format!("{field_name:?} is not a one2many field"))),
        }
    }

    /// `form.group_ids` for a many2many field: the [`M2MProxy`].
    pub fn m2m(&self, field_name: &str) -> OdooResult<M2MProxy> {
        match self.get(field_name)? {
            AttrValue::M2M(proxy) => Ok(proxy),
            _ => Err(OdooError::internal(format!("{field_name:?} is not a many2many field"))),
        }
    }

    /// `__setattr__` / `__setitem__` (form.py:363): set the given field to the
    /// given value, and proceed with the expected onchanges.
    pub async fn set(&mut self, field_name: &str, value: impl Into<SetValue>) -> OdooResult<()> {
        if self.o2m.is_some() {
            return Err(OdooError::internal(
                "O2MForm.__setattr__ consults its parent form: call set_in(parents, ...)",
            ));
        }
        self.set_with(&[], field_name, value.into()).await
    }

    /// `__setattr__` of an `O2MForm`: `parents` is the chain of enclosing
    /// forms of this sub-form, immediate parent last (the overrides consult
    /// the owner).
    pub async fn set_in(&mut self, parents: &[&Form], field_name: &str, value: impl Into<SetValue>) -> OdooResult<()> {
        self.set_with(parents, field_name, value.into()).await
    }

    async fn set_with(&mut self, parents: &[&Form], field_name: &str, value: SetValue) -> OdooResult<()> {
        let field_info = self
            .view
            .fields
            .get(field_name)
            .ok_or_else(|| OdooError::internal(format!("{field_name:?} was not found in the view")))?
            .clone();
        let ty = field_info.field_type().to_string();
        if ty == "one2many" {
            return Err(OdooError::internal(
                "Can't set an one2many field directly, use its proxy instead",
            ));
        }
        if self.get_modifier_in(parents, field_name, "readonly", None, None)? {
            return Err(OdooError::internal(format!("can't write on readonly field {field_name:?}")));
        }
        if self.get_modifier_in(parents, field_name, "invisible", None, None)? {
            return Err(OdooError::internal(format!("can't write on invisible field {field_name:?}")));
        }

        if ty == "many2many" {
            // return M2MProxy(self, field_name).set(value)
            let records = value.into_records(&field_info)?;
            let proxy = M2MProxy::new(self, field_name)?;
            return proxy.set_with(self, parents, &records).await;
        }

        let mut value = value;
        if ty == "many2one" {
            // assert isinstance(value, BaseModel) and value._name == field_info['relation']
            let relation = field_info
                .info
                .get("relation")
                .and_then(Value::as_str)
                .ok_or_else(|| OdooError::internal("KeyError: 'relation'"))?
                .to_string();
            let records = value.into_records(&field_info)?;
            if records.model_name() != relation {
                return Err(OdooError::internal(format!(
                    "trying to assign a {:?} object to a {:?} field",
                    records.model_name(),
                    relation,
                )));
            }
            // value = value.id
            value = SetValue::Value(record_id_value(&records)?);
        }

        self.values.insert(field_name, UpdateValue::Value(value.into_value()?));
        self.perform_onchange_in(parents, Some(field_name)).await?;
        Ok(())
    }

    //
    // Modifiers, contexts, evaluation
    //

    /// `_get_modifier(field_name, modifier)` (form.py:385) for a top-level
    /// form.
    pub fn get_modifier(&self, field_name: &str, modifier: &str) -> OdooResult<bool> {
        if self.o2m.is_some() {
            return Err(OdooError::internal(
                "O2MForm._get_modifier consults its parent form: call get_modifier_in(parents, ...)",
            ));
        }
        self.get_modifier_in(&[], field_name, modifier, None, None)
    }

    /// `_get_modifier` of an `O2MForm`: `parents` is the chain of enclosing
    /// forms, immediate parent last (form.py:671 - everything is
    /// readonly/invisible when the parent's field is).
    pub fn get_modifier_in(
        &self,
        parents: &[&Form],
        field_name: &str,
        modifier: &str,
        view: Option<&ViewInfo>,
        vals: Option<&Object>,
    ) -> OdooResult<bool> {
        let view = view.unwrap_or(&self.view);
        // the O2MForm override
        if let (Some(o2m), Some((parent, up))) = (&self.o2m, parents.split_last()) {
            if modifier != "required" && parent.get_modifier_in(up, &o2m.field, modifier, None, None)? {
                return Ok(true);
            }
        }

        let expr = view
            .modifiers
            .get(field_name)
            .ok_or_else(|| OdooError::internal(format!("KeyError: {field_name:?}")))?
            .get(modifier)
            .cloned()
            .unwrap_or(v!(false));
        if let Value::Bool(b) = expr {
            return Ok(b);
        }
        let expr_str = expr.as_str().unwrap_or_default().to_string();
        if expr_str == "True" {
            return Ok(true);
        }
        if expr_str == "False" {
            return Ok(false);
        }

        // if vals is None: vals = self._values
        let owned_vals;
        let vals = match vals {
            Some(vals) => vals,
            None => {
                owned_vals = self.values.to_plain_object();
                &owned_vals
            }
        };

        let mut eval_context = self.get_eval_context_in(parents, Some(vals))?;
        // return bool(safe_eval(expr, eval_context))
        let result = safe_eval(&expr_str, Some(&mut eval_context), "eval", None)?;
        Ok(result.to_bool())
    }

    /// `_get_context(field_name)` (form.py:402): the context of a given field.
    fn get_context_in(&self, parents: &[&Form], field_name: &str) -> OdooResult<Object> {
        let Some(context_str) = self.view.contexts.get(field_name) else {
            return Ok(Object::new());
        };
        let mut eval_context = self.get_eval_context_in(parents, None)?;
        let result = safe_eval(context_str, Some(&mut eval_context), "eval", None)?;
        result
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("the context of {field_name:?} did not evaluate to a dict")))
    }

    /// `_get_eval_context(values=None)` (form.py:410): the context dict to
    /// eval something.
    fn get_eval_context_in(&self, parents: &[&Form], values: Option<&Object>) -> OdooResult<Object> {
        // if values is None: values = self._get_all_values()
        let all_values;
        let values = match values {
            Some(values) => values,
            None => {
                all_values = self.get_all_values_in(parents)?;
                &all_values
            }
        };

        let record_id = record_id_value(&self.record)?;
        let mut context = Object::new();
        context.insert("id".to_string(), record_id.clone());
        context.insert("active_id".to_string(), record_id);
        context.insert(
            "active_ids".to_string(),
            Value::from_vec(self.record.ids().iter().map(Id::to_value)),
        );
        context.insert("active_model".to_string(), v!(self.record.model_name()));
        // current_date: date.today().strftime("%Y-%m-%d")
        context.insert(
            "current_date".to_string(),
            v!(Local::now().date_naive().format("%Y-%m-%d").to_string()),
        );
        for (key, value) in self.env.context() {
            context.insert(key.clone(), value.clone());
        }

        let mut eval_context = context.clone();
        eval_context.insert("context".to_string(), Value::Object(context));
        for (key, value) in values {
            eval_context.insert(key.clone(), value.clone());
        }

        // the O2MForm override (form.py:676): eval_context['parent'] = Dotter(parent._values)
        if let (Some(_o2m), Some((parent, _up))) = (&self.o2m, parents.split_last()) {
            eval_context.insert("parent".to_string(), Value::Object(parent.values.to_plain_object()));
        }
        Ok(eval_context)
    }

    //
    // Values
    //

    /// `_get_all_values` (form.py:428): the values of all fields.
    fn get_all_values_in(&self, parents: &[&Form]) -> OdooResult<Object> {
        self.get_values_in(parents, "all", None, None, None, None)
    }

    /// `_get_save_values` (form.py:477): validate and return field values
    /// modified since load/save.
    fn get_save_values(&self) -> OdooResult<Object> {
        self.get_values_in(&[], "save", None, None, None, None)
    }

    /// `_get_values(mode, values=None, view=None, modifiers_values=None,
    /// parent_link=None)` (form.py:481): validate & extract values, recursively
    /// in order to handle o2ms properly.
    ///
    /// * `mode` - `"save"` (validate and return non-readonly modified fields),
    ///   `"onchange"` (return modified fields) or `"all"` (return all field
    ///   values);
    /// * `values` - the values of the record to extract;
    /// * `view` - the view info;
    /// * `modifiers_values` - defaults to `values`, but o2ms need some
    ///   additional massaging;
    /// * `parent_link` - optional field representing "parent".
    fn get_values_in(
        &self,
        parents: &[&Form],
        mode: &str,
        values: Option<&UpdateDict>,
        view: Option<&ViewInfo>,
        modifiers_values: Option<&Object>,
        parent_link: Option<&str>,
    ) -> OdooResult<Object> {
        if !matches!(mode, "save" | "onchange" | "all") {
            return Err(OdooError::internal(format!(
                "assert mode in ('save', 'onchange', 'all'): got {mode:?}"
            )));
        }
        let values = values.unwrap_or(&self.values);
        let view = view.unwrap_or(&self.view);

        // modifiers_values = modifiers_values or values
        let owned_modifiers;
        let modifiers_values = match modifiers_values {
            Some(modifiers_values) if !modifiers_values.is_empty() => modifiers_values,
            _ => {
                owned_modifiers = values.to_plain_object();
                &owned_modifiers
            }
        };

        let mut result = Object::new();
        for (field_name, field_view_info) in &view.fields {
            if field_name == "id" || !values.contains_key(field_name) {
                continue;
            }
            let field_info = &field_view_info.info;
            let ty = field_view_info.field_type().to_string();
            let value = values.get_value(field_name)?;

            // note: maybe `invisible` should not skip `required` if model attribute
            if mode == "save"
                && matches!(value, UpdateValue::Value(Value::Bool(false)))
                && parent_link != Some(field_name.as_str())
                && ty != "boolean"
                && !self.get_modifier_in(parents, field_name, "invisible", Some(view), Some(modifiers_values))?
                && !self.get_modifier_in(parents, field_name, "column_invisible", Some(view), Some(modifiers_values))?
                && self.get_modifier_in(parents, field_name, "required", Some(view), Some(modifiers_values))?
            {
                let modifiers = view
                    .modifiers
                    .get(field_name)
                    .map(|m| Value::Object(m.clone()).py_repr())
                    .unwrap_or_default();
                return Err(OdooError::internal(format!(
                    "{field_name} is a required field ({modifiers})"
                )));
            }

            // skip unmodified fields unless all_fields
            if (mode == "save" || mode == "onchange") && !values.is_changed(field_name) {
                continue;
            }

            if mode == "save" && self.get_modifier_in(parents, field_name, "readonly", Some(view), Some(modifiers_values))?
            {
                // next(node for node in view['tree'].iter('field') if node.get('name') == field_name)
                let tree = view.parse_tree()?;
                let Some(root) = tree.root_element() else {
                    return Err(OdooError::internal("empty view architecture"));
                };
                let Some(field_node) = root
                    .iter_tag("field")
                    .into_iter()
                    .find(|node| node.get("name") == Some(field_name.as_str()))
                else {
                    return Err(OdooError::internal(format!(
                        "StopIteration: no field node named {field_name:?} in the view tree"
                    )));
                };
                if field_node.get("force_save").is_none() {
                    continue;
                }
            }

            if ty == "one2many" {
                if mode == "all" {
                    // in the context of an eval, format it as a list of ids
                    let ids = match value.as_x2m() {
                        Some(x2m) => Value::from_vec(x2m.keys().iter().map(X2MKey::to_value)),
                        None => value.to_plain_value(),
                    };
                    result.insert(field_name.clone(), ids);
                } else {
                    let subview = field_view_info
                        .edition_view
                        .as_ref()
                        .ok_or_else(|| OdooError::internal(format!("KeyError: 'edition_view' for {field_name:?}")))?;
                    // related o2m don't have a relation_field
                    let relation_field =
                        field_info.get("relation_field").and_then(Value::as_str).map(str::to_string);
                    let o2m = value_as_o2m(value)?;
                    let commands = o2m.to_commands_with(&mut |vals| {
                        // modifiers_values={'id': False, **vals, 'parent': Dotter(values)}
                        let mut mods = Object::new();
                        mods.insert("id".to_string(), v!(false));
                        for (key, val) in vals.to_plain_object() {
                            mods.insert(key, val);
                        }
                        mods.insert("parent".to_string(), Value::Object(values.to_plain_object()));
                        self.get_values_in(
                            parents,
                            mode,
                            Some(vals),
                            Some(subview.as_ref()),
                            Some(&mods),
                            relation_field.as_deref(),
                        )
                    })?;
                    result.insert(field_name.clone(), Value::from_vec(commands));
                }
            } else if ty == "many2many" {
                if mode == "all" {
                    // in the context of an eval, format it as a list of ids
                    let ids = match value.as_x2m() {
                        Some(x2m) => Value::from_vec(x2m.keys().iter().map(X2MKey::to_value)),
                        None => value.to_plain_value(),
                    };
                    result.insert(field_name.clone(), ids);
                } else {
                    let commands = value_as_m2m(value)?.to_commands()?;
                    result.insert(field_name.clone(), Value::from_vec(commands));
                }
            } else if ty == "binary" {
                if let UpdateValue::Value(Value::Object(object)) = value {
                    if !object.contains_key("content") {
                        // field is just read and not modified
                        continue;
                    }
                }
                result.insert(field_name.clone(), value.to_plain_value());
            } else {
                result.insert(field_name.clone(), value.to_plain_value());
            }
        }
        Ok(result)
    }

    //
    // Onchange
    //

    /// `_perform_onchange(field_name=None)` (form.py:562): call `onchange()`
    /// on the record and apply the result. Returns `None` when the field has no
    /// onchange to call, the onchange result otherwise.
    async fn perform_onchange_in(
        &mut self,
        parents: &[&Form],
        field_name: Option<&str>,
    ) -> OdooResult<Option<Value>> {
        // marks onchange source as changed
        let field_names: Vec<&str> = match field_name {
            Some(field_name) => {
                self.values.mark_changed(field_name);
                vec![field_name]
            }
            None => Vec::new(),
        };

        // skip calling onchange() if there's no on_change on the field
        if let Some(field_name) = field_name {
            let has_onchange = self.view.onchange.get(field_name).map_or(false, Value::is_truthy);
            if !has_onchange {
                return Ok(None);
            }
        }

        let mut record = self.record.clone();

        // if the onchange is triggered by a field, add the context of that field
        if let Some(field_name) = field_name {
            let context = self.get_context_in(parents, field_name)?;
            if !context.is_empty() {
                record = record.with_context(context);
            }
        }

        let values = self.get_onchange_values_in(parents)?;
        let fields_spec = self.view.fields_spec.clone();
        let field_names_value = Value::from_vec(field_names.iter().map(|name| Value::from(*name)));
        let result = ret_value(
            record
                .call(
                    "onchange",
                    &[Value::Object(values), field_names_value, Value::Object(fields_spec)],
                    &Object::new(),
                )
                .await?,
        )?;
        self.env.flush_all().await?;
        self.env.transaction().clear().await; // discard cache and pending recomputations

        // if w := result.get('warning'): ...
        if let Some(w) = result.get("warning").filter(|w| w.is_truthy()) {
            match w.as_object().filter(|o| o.contains_key("title") && o.contains_key("message")) {
                Some(w) => {
                    let title = w.get("title").map(Value::to_string).unwrap_or_default();
                    let message = w.get("message").map(Value::to_string).unwrap_or_default();
                    log::warn!(target: "odoo.tests.form.onchange", "{title} {message}");
                }
                None => {
                    log::error!(
                        target: "odoo.tests.form.onchange",
                        "received invalid warning {} from onchange on {:?} (should be a dict with keys `title` and `message`)",
                        w.py_repr(),
                        field_names,
                    );
                }
            }
        }

        if field_name.is_none() {
            // fill in whatever fields are still missing with falsy values
            for (fname, field_view_info) in &self.view.fields {
                if !self.values.contains_key(fname) {
                    let value = cleanup_from_default(field_view_info.field_type(), v!(false))?;
                    self.values.insert(fname, value);
                }
            }
        }

        if let Some(value) = result.get("value").filter(|v| v.is_truthy()).cloned() {
            let onchange_values = value
                .as_object()
                .ok_or_else(|| OdooError::internal("onchange result 'value' is not a dict"))?
                .clone();
            self.apply_onchange(&onchange_values)?;
        }

        Ok(Some(result))
    }

    /// `_get_onchange_values` (form.py:612): return modified field values for
    /// onchange.
    fn get_onchange_values_in(&self, parents: &[&Form]) -> OdooResult<Object> {
        let mut values = self.get_values_in(parents, "onchange", None, None, None, None)?;
        // the O2MForm override (form.py:681): computed o2m may not have a
        // relation_field(?)
        if let (Some(o2m), Some((parent, up))) = (&self.o2m, parents.split_last()) {
            if let Some(relation_field) = o2m.field_info.info.get("relation_field").and_then(Value::as_str) {
                let mut parent_values = parent.get_onchange_values_in(up)?;
                let parent_id = record_id_value(&parent.record)?;
                if parent_id.is_truthy() {
                    parent_values.insert("id".to_string(), parent_id);
                }
                values.insert(relation_field.to_string(), Value::Object(parent_values));
            }
        }
        Ok(values)
    }

    /// `_apply_onchange(values)` (form.py:616).
    fn apply_onchange(&mut self, onchange_values: &Object) -> OdooResult<()> {
        Form::apply_onchange_rec(&mut self.values, &self.view.fields, onchange_values)
    }

    /// `_apply_onchange_(values, fields, onchange_values)` (form.py:619).
    fn apply_onchange_rec(
        values: &mut UpdateDict,
        fields: &IndexMap<String, FieldViewInfo>,
        onchange_values: &Object,
    ) -> OdooResult<()> {
        for (fname, value) in onchange_values {
            let field_info = fields
                .get(fname)
                .ok_or_else(|| OdooError::internal(format!("KeyError: {fname:?}")))?;
            let ty = field_info.field_type().to_string();
            if ty == "one2many" || ty == "many2many" {
                let empty_fields: IndexMap<String, FieldViewInfo> = IndexMap::new();
                let subfields: &IndexMap<String, FieldViewInfo> = if ty == "one2many" {
                    &field_info
                        .edition_view
                        .as_ref()
                        .ok_or_else(|| OdooError::internal("KeyError: 'edition_view'"))?
                        .fields
                } else {
                    &empty_fields
                };
                let field_value = values.get_x2m_mut(fname)?;
                let commands = value
                    .as_slice()
                    .ok_or_else(|| OdooError::internal(format!("expected a list of commands for {fname:?}")))?;
                for cmd in commands {
                    let parts = cmd.as_slice().ok_or_else(|| {
                        OdooError::internal(format!(
                            "expected a command triple in {fname:?}, got {}",
                            cmd.py_repr()
                        ))
                    })?;
                    let code = parts
                        .first()
                        .and_then(Value::as_i64)
                        .ok_or_else(|| OdooError::internal(format!("invalid o2m command {}", cmd.py_repr())))?;
                    let id_value = parts.get(1).cloned().unwrap_or(null);
                    let payload = parts.get(2).cloned().unwrap_or(null);
                    let id = X2MKey::from_value(&id_value)?;
                    if code == Command::Create.code() {
                        // vals = UpdateDict(convert_read_to_form(dict.fromkeys(subfields, False), subfields))
                        let mut from_keys = Object::new();
                        for name in subfields.keys() {
                            from_keys.insert(name.clone(), v!(false));
                        }
                        let mut vals = convert_read_to_form(&from_keys, subfields)?;
                        Self::apply_onchange_rec(&mut vals, subfields, command_payload(&payload, fname)?)?;
                        field_value.create(vals);
                    } else if code == Command::Update.code() {
                        // vals = field_value.get_vals(cmd[1])
                        let vals = field_value.get_vals_mut(&id)?;
                        Self::apply_onchange_rec(vals, subfields, command_payload(&payload, fname)?)?;
                    } else if code == Command::Delete.code() || code == Command::Unlink.code() {
                        field_value.remove(&id)?;
                    } else if code == Command::Link.code() {
                        field_value.add(id, convert_read_to_form(command_payload(&payload, fname)?, subfields)?)?;
                    } else {
                        return Err(OdooError::internal(format!(
                            "Unexpected onchange() o2m command {}",
                            Value::Int(code).py_repr()
                        )));
                    }
                }
            } else {
                values.insert(fname, UpdateValue::Value(value.clone()));
            }
            values.mark_changed(fname);
        }
        Ok(())
    }

    //
    // Saving
    //

    /// `save()` (form.py:440): save the form (if necessary) and return the
    /// current record:
    ///
    /// * does not save `readonly` fields;
    /// * does not save unmodified fields (during edition) - any assignment or
    ///   onchange return marks the field as modified, even if set to its
    ///   current value.
    ///
    /// When nothing must be saved, it simply returns the current record.
    pub async fn save(&mut self) -> OdooResult<Records> {
        if self.o2m.is_some() {
            return Err(OdooError::internal(
                "O2MForm.save needs the owning form: call save_in(owner, parents)",
            ));
        }
        let values = self.get_save_values()?;
        if self.record.is_empty() || !values.is_empty() {
            // save and reload
            // [record_values] = self._record.web_save(values, self._view['fields_spec'])
            let args = [Value::Object(values), Value::Object(self.view.fields_spec.clone())];
            let ret = self.record.call("web_save", &args, &Object::new()).await?;
            let record_values = single_object(ret_value(ret)?)?;
            self.env.flush_all().await?;
            self.env.transaction().clear().await;

            if self.record.is_empty() {
                let id = Id::from_value(
                    record_values
                        .get("id")
                        .ok_or_else(|| OdooError::internal("KeyError: 'id'"))?,
                )?;
                self.record = self.record.browse(vec![id]);
            }

            let values = convert_read_to_form(&record_values, &self.view.fields)?;
            self.values.clear();
            self.values.update_from(&values);
        }
        Ok(self.record.clone())
    }

    /// `save()` of an `O2MForm` (form.py:693): store the line into the owning
    /// form's field value, then run the owner's onchange for the field.
    /// `owner` is the form holding the one2many field; `owner_parents` its own
    /// chain of enclosing forms.
    pub async fn save_in(&mut self, owner: &mut Form, owner_parents: &[&Form]) -> OdooResult<()> {
        let (field, index) = match &self.o2m {
            Some(o2m) => (o2m.field.clone(), o2m.index),
            None => {
                return Err(OdooError::internal(
                    "save_in is for an O2MForm; use save() for a top-level form",
                ))
            }
        };
        // values = self._get_save_values() (the O2MForm override)
        let values = {
            let mut parents: Vec<&Form> = owner_parents.to_vec();
            parents.push(&*owner);
            self.get_save_values_in(&parents)?
        };
        let field_value = owner.values.get_o2m_mut(&field)?;
        if index.is_none() {
            field_value.create(values);
        } else {
            // id_ = field_value[self._index]
            let index = index.expect("checked above");
            let id = field_value.get(index as isize).ok_or_else(|| {
                OdooError::internal(format!("IndexError: list index out of range ({index})"))
            })?;
            field_value.update(&id, values, &[])?;
        }

        owner.perform_onchange_in(owner_parents, Some(&field)).await?;
        Ok(())
    }

    /// `_get_save_values` of an `O2MForm` (form.py:705): validate and return
    /// field values modified since load/save.
    fn get_save_values_in(&self, parents: &[&Form]) -> OdooResult<UpdateDict> {
        let values = UpdateDict::from_update_dict(&self.values);
        for field_name in self.view.fields.keys() {
            let required = self.get_modifier_in(parents, field_name, "required", None, None)?;
            let column_invisible = self.get_modifier_in(parents, field_name, "column_invisible", None, None)?;
            let invisible = self.get_modifier_in(parents, field_name, "invisible", None, None)?;
            if required && !(column_invisible || invisible) {
                // assert values[field_name] is not False
                if matches!(values.get_value(field_name)?, UpdateValue::Value(Value::Bool(false))) {
                    return Err(OdooError::internal(format!("{field_name:?} is a required field")));
                }
            }
        }
        Ok(values)
    }

    /// `record` (form.py:469): the record being edited by the form. This
    /// attribute is readonly and can only be accessed when the form has no
    /// pending changes.
    pub fn record(&self) -> OdooResult<Records> {
        if !self.values.changed().is_empty() {
            return Err(OdooError::internal(
                "the form has pending changes (assert not self._values._changed)",
            ));
        }
        Ok(self.record.clone())
    }

    /// `__exit__(self, exc_type, exc_value, traceback)` (form.py:436): save
    /// the form unless the body raised. `has_error` is `exc_type is not None`.
    pub async fn exit(&mut self, has_error: bool) -> OdooResult<()> {
        if !has_error {
            self.save().await?;
        }
        Ok(())
    }

    /// `__exit__` of an `O2MForm`: the save goes through the owner form.
    pub async fn exit_in(
        &mut self,
        owner: &mut Form,
        owner_parents: &[&Form],
        has_error: bool,
    ) -> OdooResult<()> {
        if !has_error {
            self.save_in(owner, owner_parents).await?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

/// `record.id` as a dynamic value: `False` for an empty recordset
/// (fields_misc.py, `Id.__get__`), the id of a singleton, `Expected
/// singleton:` otherwise.
fn record_id_value(record: &Records) -> OdooResult<Value> {
    match record.len() {
        0 => Ok(v!(false)),
        1 => Ok(record.ids()[0].to_value()),
        _ => Err(OdooError::internal(format!("Expected singleton: {record}"))),
    }
}

/// `self._env['ir.ui.view']._get_view_refs(node)` (form.py:297): the context
/// refs of a view node. The Python method takes the lxml node itself; the
/// port's calling convention carries only `Value`s, so the call stays a
/// `todo!` until the ORM settles an XML-node convention.
fn get_view_refs(_node: XmlNode<'_>) -> Object {
    todo!(
        "TODO(port): form.py:297 uses ir.ui.view._get_view_refs(node) - an lxml node \
         argument with no Value representation (unit orm-access)"
    )
}

/// `Model.browse(value)` for a many2one value: a falsy id (`False`, `0`, a
/// `NewId`) gives an empty recordset (models.py:5379 `if not ids: ids = ()`).
fn browse_id_value(model: &Records, value: &Value) -> OdooResult<Records> {
    match value {
        Value::Bool(false) | Value::Null => Ok(model.browse(())),
        _ => {
            let id = Id::from_value(value)?;
            if id.is_truthy() {
                Ok(model.browse(vec![id]))
            } else {
                Ok(model.browse(()))
            }
        }
    }
}

/// The `Ret` of a method call as a dynamic value.
fn ret_value(ret: Ret) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Err(OdooError::internal(
            "the method returned None where a value was expected",
        )),
        Ret::Records(recs) => Err(OdooError::internal(format!(
            "the method returned a recordset ({recs}) where a value was expected"
        ))),
    }
}

/// `[record_values] = ...`: unpack a one-element list of dicts.
fn single_object(value: Value) -> OdooResult<Object> {
    let list = value
        .as_slice()
        .ok_or_else(|| OdooError::internal(format!("expected a list with one dict, got {}", value.py_repr())))?;
    if list.len() != 1 {
        return Err(OdooError::internal(format!(
            "expected a list with one dict, got {} values",
            list.len()
        )));
    }
    list[0]
        .as_object()
        .cloned()
        .ok_or_else(|| OdooError::internal("expected a list with one dict"))
}

/// The third element of an o2m command as a dict.
fn command_payload<'a>(payload: &'a Value, fname: &str) -> OdooResult<&'a Object> {
    payload.as_object().ok_or_else(|| {
        OdooError::internal(format!(
            "expected a values dict in the commands of {fname:?}, got {}",
            payload.py_repr()
        ))
    })
}

/// `value` as an `O2MValue`.
fn value_as_o2m(value: &UpdateValue) -> OdooResult<&O2MValue> {
    match value {
        UpdateValue::O2M(o2m) => Ok(o2m),
        other => Err(OdooError::internal(format!("expected an O2MValue, got {other}"))),
    }
}

/// `value` as an `M2MValue`.
fn value_as_m2m(value: &UpdateValue) -> OdooResult<&M2MValue> {
    match value {
        UpdateValue::M2M(m2m) => Ok(m2m),
        other => Err(OdooError::internal(format!("expected an M2MValue, got {other}"))),
    }
}

/// `record.id` as an [`X2MKey`]: the id, `0` for the `False` of an empty
/// recordset (Python's `False` compares and hashes equal to `0`).
fn record_id_key(record: &Records) -> OdooResult<X2MKey> {
    x2m_key_of(&record_id_value(record)?)
}

/// An id value as an [`X2MKey`].
fn x2m_key_of(value: &Value) -> OdooResult<X2MKey> {
    match value {
        Value::Bool(false) | Value::Null => Ok(X2MKey::Id(0)),
        _ => X2MKey::from_value(value),
    }
}

/// Python `records.ids` as keys: new ids contribute their origin (OriginIds).
fn id_key_of(id: &Id) -> X2MKey {
    match id {
        Id::Db(id) => X2MKey::Id(*id),
        Id::New(new_id) => X2MKey::Id(new_id.origin().unwrap_or(0)),
    }
}

// ---------------------------------------------------------------------------
// module-level functions
// ---------------------------------------------------------------------------

/// `convert_read_to_form(values, model_fields)` (form.py:998): convert the
/// values `web_read` returns into form values - x2many become their value
/// objects, datetimes become their server-format string.
pub fn convert_read_to_form(
    values: &Object,
    model_fields: &IndexMap<String, FieldViewInfo>,
) -> OdooResult<UpdateDict> {
    let mut result = UpdateDict::new();
    for (fname, value) in values {
        // field_info = {'type': 'id'} if fname == 'id' else model_fields[fname]
        let ty = if fname == "id" {
            "id".to_string()
        } else {
            let field_info = model_fields
                .get(fname)
                .ok_or_else(|| OdooError::internal(format!("KeyError: {fname:?}")))?;
            field_info.field_type().to_string()
        };
        let converted = match ty.as_str() {
            "one2many" => {
                let records = value.as_slice().unwrap_or(&[]);
                match model_fields.get(fname).and_then(|f| f.edition_view.as_ref()) {
                    Some(edition_view) => {
                        let subfields = &edition_view.fields;
                        let mut vals_list = Vec::with_capacity(records.len());
                        for vals in records {
                            let vals = vals
                                .as_object()
                                .ok_or_else(|| OdooError::internal("expected a dict per o2m record"))?;
                            vals_list.push(convert_read_to_form(vals, subfields)?);
                        }
                        UpdateValue::O2M(O2MValue::new(vals_list)?)
                    }
                    None => {
                        // value = O2MValue({'id': id_} for id_ in (value or ()))
                        let mut vals_list = Vec::with_capacity(records.len());
                        for id in records {
                            let mut vals = UpdateDict::new();
                            vals.insert("id", UpdateValue::Value(id.clone()));
                            vals_list.push(vals);
                        }
                        UpdateValue::O2M(O2MValue::new(vals_list)?)
                    }
                }
            }
            "many2many" => {
                let ids = value.as_slice().unwrap_or(&[]);
                let mut vals_list = Vec::with_capacity(ids.len());
                for id in ids {
                    let mut vals = UpdateDict::new();
                    vals.insert("id", UpdateValue::Value(id.clone()));
                    vals_list.push(vals);
                }
                UpdateValue::M2M(M2MValue::new(vals_list)?)
            }
            "datetime" if value.as_datetime().is_some() => {
                // fields.Datetime.to_string(value)
                UpdateValue::Value(v!(
                    value
                        .as_datetime()
                        .expect("checked above")
                        .format("%Y-%m-%d %H:%M:%S")
                        .to_string()
                ))
            }
            "date" if value.as_date().is_some() => {
                // fields.Date.to_string(value)
                UpdateValue::Value(v!(
                    value.as_date().expect("checked above").format("%Y-%m-%d").to_string()
                ))
            }
            _ => UpdateValue::Value(value.clone()),
        };
        result.insert(fname, converted);
    }
    Ok(result)
}

/// `_cleanup_from_default(type_, value)` (form.py:1018).
pub fn cleanup_from_default(ty: &str, value: Value) -> OdooResult<UpdateValue> {
    if !value.is_truthy() {
        return Ok(match ty {
            "one2many" => UpdateValue::O2M(O2MValue::empty()),
            "many2many" => UpdateValue::M2M(M2MValue::empty()),
            "integer" | "float" => UpdateValue::Value(v!(0)),
            _ => UpdateValue::Value(value),
        });
    }
    match ty {
        "one2many" => Err(OdooError::internal("NotImplementedError")),
        "datetime" if value.as_datetime().is_some() => Ok(UpdateValue::Value(v!(
            value
                .as_datetime()
                .expect("checked above")
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        ))),
        "date" if value.as_date().is_some() => Ok(UpdateValue::Value(v!(
            value.as_date().expect("checked above").format("%Y-%m-%d").to_string()
        ))),
        _ => Ok(UpdateValue::Value(value)),
    }
}

/// `get_static_context(context_str)` (form.py:1037): parse the given context
/// string, and return the literal part of it.
pub fn get_static_context(context_str: &str) -> OdooResult<Object> {
    // context_ast = ast.parse(context_str.strip(), mode='eval').body
    let code = compile_codeobj(context_str.trim(), "<unknown>", EvalMode::Eval)
        .map_err(|e| OdooError::internal(format!("{}: {}", e.kind.name(), e.message)))?;
    // assert isinstance(context_ast, ast.Dict)
    let Some(Expr::Dict { keys, values }) = code.expression else {
        return Err(OdooError::internal(
            "assert isinstance(context_ast, ast.Dict): the context string is not a dict literal",
        ));
    };
    let mut result = Object::new();
    for (key_ast, val_ast) in keys.iter().zip(values.iter()) {
        // `try: key = ast.literal_eval(key_ast); val = ast.literal_eval(val_ast)
        //  except ValueError: pass`
        let Some(key_ast) = key_ast else { continue };
        if let (Ok(key), Ok(val)) = (literal_eval(key_ast), literal_eval(val_ast)) {
            let key = match key {
                Value::Str(key) => key,
                other => other.to_string(),
            };
            result.insert(key, val);
        }
    }
    Ok(result)
}

/// `ast.literal_eval` over the ported expression AST: constants, tuples,
/// lists, dicts and signed numbers; anything else is the `ValueError` Python
/// raises for malformed literals.
fn literal_eval(expr: &Expr) -> OdooResult<Value> {
    match expr {
        Expr::Constant(value) => Ok(value.clone()),
        Expr::Tuple(items) => Ok(Value::Tuple(
            items.iter().map(literal_eval).collect::<OdooResult<Vec<_>>>()?,
        )),
        Expr::List(items) => Ok(Value::Array(
            items.iter().map(literal_eval).collect::<OdooResult<Vec<_>>>()?,
        )),
        Expr::Dict { keys, values } => {
            let mut object = Object::new();
            for (key_ast, val_ast) in keys.iter().zip(values.iter()) {
                let Some(key_ast) = key_ast else {
                    return Err(OdooError::internal("ValueError: ** unpacking in a literal"));
                };
                let key = literal_eval(key_ast)?;
                let key = match key {
                    Value::Str(key) => key,
                    other => other.to_string(),
                };
                object.insert(key, literal_eval(val_ast)?);
            }
            Ok(Value::Object(object))
        }
        Expr::UnaryOp { op, operand } => {
            // ast.literal_eval accepts signed numbers (`-1`, `+1`)
            let value = literal_eval(operand)?;
            match (op, &value) {
                (UnaryOpKind::USub, Value::Int(n)) => Ok(Value::Int(-n)),
                (UnaryOpKind::USub, Value::Float(n)) => Ok(Value::Float(-n)),
                (UnaryOpKind::USub, Value::Bool(b)) => Ok(Value::Int(if *b { -1 } else { 0 })),
                (UnaryOpKind::UAdd, Value::Int(n)) => Ok(Value::Int(*n)),
                (UnaryOpKind::UAdd, Value::Float(n)) => Ok(Value::Float(*n)),
                _ => Err(OdooError::internal("ValueError: malformed node or string")),
            }
        }
        _ => Err(OdooError::internal("ValueError: malformed node or string")),
    }
}

// ---------------------------------------------------------------------------
// proxies
// ---------------------------------------------------------------------------

/// `X2MProxy` (form.py:853): a proxy represents the value of an x2many field,
/// but not directly. Instead, it provides an API to add, remove or edit
/// records in the value.
///
/// Python holds `_form` (the owning form), `_field`, `_field_info` and
/// `_field_value` (an alias into the form's values). The port stores the field
/// name and a copy of the field info; the value lives in the owning form,
/// which every method takes as its `owner` parameter - no borrow of the form
/// is held across the mutations (the Rust aliasing rules forbid what Python's
/// object graph does for free).
#[derive(Clone, Debug)]
pub struct X2MProxy {
    /// `_field`: the name of the x2many field.
    pub field: String,
    /// `_field_info`: the field info in the view.
    pub field_info: FieldViewInfo,
}

impl X2MProxy {
    /// `X2MProxy(form, field_name)` (form.py:861).
    pub fn new(form: &Form, field_name: &str) -> OdooResult<X2MProxy> {
        let field_info = form
            .view
            .fields
            .get(field_name)
            .ok_or_else(|| OdooError::internal(format!("{field_name:?} was not found in the view")))?
            .clone();
        Ok(X2MProxy { field: field_name.to_string(), field_info })
    }

    /// `ids` (form.py:867): `list(self._field_value)`.
    pub fn ids(&self, owner: &Form) -> OdooResult<Vec<X2MKey>> {
        Ok(owner.values.get_x2m(&self.field)?.keys())
    }

    /// `_assert_editable` (form.py:871).
    pub fn assert_editable(&self, owner: &Form, owner_parents: &[&Form]) -> OdooResult<()> {
        if owner.get_modifier_in(owner_parents, &self.field, "readonly", None, None)? {
            return Err(OdooError::internal(format!("field {:?} is not editable", self.field)));
        }
        if owner.get_modifier_in(owner_parents, &self.field, "invisible", None, None)? {
            return Err(OdooError::internal(format!("field {:?} is not visible", self.field)));
        }
        Ok(())
    }

    /// `_field_info['relation']`.
    fn relation(&self) -> OdooResult<&str> {
        self.field_info
            .info
            .get("relation")
            .and_then(Value::as_str)
            .ok_or_else(|| OdooError::internal("KeyError: 'relation'"))
    }
}

/// `O2MProxy` (form.py:876): proxy object for editing the value of a one2many
/// field.
#[derive(Clone, Debug)]
pub struct O2MProxy(X2MProxy);

impl std::ops::Deref for O2MProxy {
    type Target = X2MProxy;

    fn deref(&self) -> &X2MProxy {
        &self.0
    }
}

impl O2MProxy {
    /// `O2MProxy(form, field_name)`.
    pub fn new(form: &Form, field_name: &str) -> OdooResult<O2MProxy> {
        Ok(O2MProxy(X2MProxy::new(form, field_name)?))
    }

    /// `__len__` (form.py:878).
    pub fn len(&self, owner: &Form) -> OdooResult<usize> {
        Ok(owner.values.get_o2m(&self.field)?.len())
    }

    /// `not proxy`.
    pub fn is_empty(&self, owner: &Form) -> OdooResult<bool> {
        Ok(self.len(owner)? == 0)
    }

    /// `_model` (form.py:881): the comodel, with the field's context.
    pub fn model(&self, owner: &Form, owner_parents: &[&Form]) -> OdooResult<Records> {
        let mut model = owner.env.model(self.relation()?);
        let context = owner.get_context_in(owner_parents, &self.field)?;
        if !context.is_empty() {
            model = model.with_context(context);
        }
        Ok(model)
    }

    /// `_records` (form.py:889): `self._field_value.to_list_of_vals()`.
    pub fn records(&self, owner: &Form) -> OdooResult<Vec<UpdateDict>> {
        Ok(owner.values.get_o2m(&self.field)?.to_list_of_vals())
    }

    /// `new()` (form.py:893): an `O2MForm` for a new one2many record,
    /// properly initialised.
    ///
    /// The form is created from the list view if editable, or the field's form
    /// view otherwise. (The Python name `new` is taken by the constructor of
    /// the port's handle, hence `new_form`.)
    pub async fn new_form(&self, owner: &Form, owner_parents: &[&Form]) -> OdooResult<Form> {
        self.assert_editable(owner, owner_parents)?;
        Form::o2m_form(owner, owner_parents, &self.field, None).await
    }

    /// `edit(index)` (form.py:905): an `O2MForm` to edit the pre-existing
    /// one2many record.
    pub async fn edit(&self, owner: &Form, owner_parents: &[&Form], index: usize) -> OdooResult<Form> {
        self.assert_editable(owner, owner_parents)?;
        Form::o2m_form(owner, owner_parents, &self.field, Some(index)).await
    }

    /// `remove(index)` (form.py:917): removes the record at `index` from the
    /// parent form.
    pub async fn remove(&self, owner: &mut Form, owner_parents: &[&Form], index: usize) -> OdooResult<()> {
        self.assert_editable(&*owner, owner_parents)?;
        // self._field_value.remove(self._field_value[index])
        let id = owner
            .values
            .get_o2m(&self.field)?
            .get(index as isize)
            .ok_or_else(|| OdooError::internal(format!("IndexError: list index out of range ({index})")))?;
        owner.values.get_o2m_mut(&self.field)?.remove(&id)?;
        owner.perform_onchange_in(owner_parents, Some(&self.field)).await?;
        Ok(())
    }
}

/// `M2MProxy` (form.py:927): proxy object for editing the value of a
/// many2many field. Behaves as a sequence of recordsets, can be indexed to get
/// the underlying recordsets.
#[derive(Clone, Debug)]
pub struct M2MProxy(X2MProxy);

impl std::ops::Deref for M2MProxy {
    type Target = X2MProxy;

    fn deref(&self) -> &X2MProxy {
        &self.0
    }
}

impl M2MProxy {
    /// `M2MProxy(form, field_name)`.
    pub fn new(form: &Form, field_name: &str) -> OdooResult<M2MProxy> {
        Ok(M2MProxy(X2MProxy::new(form, field_name)?))
    }

    /// `__getitem__(index)` (form.py:933): the comodel recordset browsed on
    /// the id at `index`.
    pub fn get(&self, owner: &Form, index: isize) -> OdooResult<Records> {
        let comodel_name = self.relation()?;
        let key = owner
            .values
            .get_m2m(&self.field)?
            .get(index)
            .ok_or_else(|| OdooError::internal(format!("IndexError: list index out of range ({index})")))?;
        Ok(browse_id_value(&owner.env.model(comodel_name), &key.to_value())?)
    }

    /// `__len__` (form.py:937).
    pub fn len(&self, owner: &Form) -> OdooResult<usize> {
        Ok(owner.values.get_m2m(&self.field)?.len())
    }

    /// `not proxy`.
    pub fn is_empty(&self, owner: &Form) -> OdooResult<bool> {
        Ok(self.len(owner)? == 0)
    }

    /// `__iter__` (form.py:940): `iter(self._form._env[comodel_name]
    /// .browse(self._field_value))` - the recordset the Python code iterates.
    pub fn iter_recs(&self, owner: &Form) -> OdooResult<Records> {
        let comodel_name = self.relation()?;
        let model = owner.env.model(comodel_name);
        let mut ids = Vec::new();
        for key in owner.values.get_m2m(&self.field)?.keys() {
            ids.push(Id::from_value(&key.to_value())?);
        }
        Ok(model.browse(ids))
    }

    /// `__contains__(record)` (form.py:945).
    pub fn contains(&self, owner: &Form, record: &Records) -> OdooResult<bool> {
        let comodel_name = self.relation()?;
        if record.model_name() != comodel_name {
            return Err(OdooError::internal(format!(
                "trying to assign a {:?} object to a {:?} field",
                record.model_name(),
                comodel_name,
            )));
        }
        let id = record_id_key(record)?;
        Ok(owner.values.get_m2m(&self.field)?.contains(&id))
    }

    /// `add(record)` (form.py:950): adds `record` to the field, the record
    /// must already exist. The addition will only be finalized when the parent
    /// record is saved.
    pub async fn add(&self, owner: &mut Form, owner_parents: &[&Form], record: &Records) -> OdooResult<()> {
        self.assert_editable(&*owner, owner_parents)?;
        let comodel_name = self.relation()?;
        if record.model_name() != comodel_name {
            return Err(OdooError::internal(format!(
                "trying to assign a {:?} object to a {:?} field",
                record.model_name(),
                comodel_name,
            )));
        }

        let id_value = record_id_value(record)?;
        let id = x2m_key_of(&id_value)?;
        if !owner.values.get_m2m(&self.field)?.contains(&id) {
            let mut vals = UpdateDict::new();
            vals.insert("id", UpdateValue::Value(id_value));
            owner.values.get_m2m_mut(&self.field)?.add(id, vals)?;
            owner.perform_onchange_in(owner_parents, Some(&self.field)).await?;
        }
        Ok(())
    }

    /// `remove(id=None, index=None)` (form.py:966): removes a record at a
    /// certain index or with a provided id from the field.
    pub async fn remove(
        &self,
        owner: &mut Form,
        owner_parents: &[&Form],
        id: Option<i64>,
        index: Option<usize>,
    ) -> OdooResult<()> {
        self.assert_editable(&*owner, owner_parents)?;
        // assert (id is None) ^ (index is None)
        if id.is_some() == index.is_some() {
            return Err(OdooError::internal("can remove by either id or index"));
        }
        let key = match id {
            Some(id) => X2MKey::Id(id),
            None => {
                let index = index.expect("checked above");
                owner
                    .values
                    .get_m2m(&self.field)?
                    .get(index as isize)
                    .ok_or_else(|| {
                        OdooError::internal(format!("IndexError: list index out of range ({index})"))
                    })?
            }
        };
        owner.values.get_m2m_mut(&self.field)?.remove(&key)?;
        owner.perform_onchange_in(owner_parents, Some(&self.field)).await?;
        Ok(())
    }

    /// `set(records)` (form.py:977): set the field value to be `records`.
    pub async fn set_with(&self, owner: &mut Form, owner_parents: &[&Form], records: &Records) -> OdooResult<()> {
        self.assert_editable(&*owner, owner_parents)?;
        let comodel_name = self.relation()?;
        if records.model_name() != comodel_name {
            return Err(OdooError::internal(format!(
                "trying to assign a {:?} object to a {:?} field",
                records.model_name(),
                comodel_name,
            )));
        }

        // if set(records.ids) != set(self._field_value):
        let wanted: HashSet<X2MKey> = records.ids().iter().map(id_key_of).collect();
        let current: HashSet<X2MKey> = owner.values.get_m2m(&self.field)?.iter().cloned().collect();
        if wanted != current {
            owner.values.get_m2m_mut(&self.field)?.clear();
            for id in records.ids() {
                let key = id_key_of(id);
                let mut vals = UpdateDict::new();
                vals.insert("id", UpdateValue::Value(key.to_value()));
                owner.values.get_m2m_mut(&self.field)?.add(key, vals)?;
            }
            owner.perform_onchange_in(owner_parents, Some(&self.field)).await?;
        }
        Ok(())
    }

    /// `clear()` (form.py:990): removes all existing records in the m2m.
    pub async fn clear(&self, owner: &mut Form, owner_parents: &[&Form]) -> OdooResult<()> {
        self.assert_editable(&*owner, owner_parents)?;
        owner.values.get_m2m_mut(&self.field)?.clear();
        owner.perform_onchange_in(owner_parents, Some(&self.field)).await?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::model_class::{ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;

    /// A registry with `res.partner` (used as comodel of itself).
    fn test_env() -> Environment {
        let mut registry = Registry::init("test_db_form", Vec::new());
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), FieldDef::char("name"));
        registry.models.insert("res.partner".into(), Arc::new(class));
        Environment::detached(Arc::new(registry))
    }

    /// A hand-built `ViewInfo`: `fields` is `(name, type)`, `modifiers` is
    /// `(field, modifier, expression)`, `arch` the architecture string the
    /// `force_save` lookups re-parse.
    fn build_view(arch: &str, fields: &[(&str, &str)], modifiers: &[(&str, &str, &str)]) -> ViewInfo {
        let mut view = ViewInfo {
            arch: arch.to_string(),
            fields: fields
                .iter()
                .map(|(name, ty)| (name.to_string(), FieldViewInfo::of(vals! {"type": *ty})))
                .collect(),
            fields_spec: Object::new(),
            modifiers: modifiers.iter().fold(IndexMap::new(), |mut acc, (field, modifier, expr)| {
                acc.entry((*field).to_string())
                    .or_insert_with(Object::new)
                    .insert((*modifier).to_string(), v!(*expr));
                acc
            }),
            contexts: IndexMap::new(),
            onchange: Object::new(),
            keep_alive: Vec::new(),
        };
        view.fields.insert("id".to_string(), FieldViewInfo::of(vals! {"type": "id"}));
        // `_process_view` gives every field of the view a modifiers entry
        // (possibly empty); mirror it here, `_get_modifier` expects it
        for (name, _) in fields {
            view.modifiers.entry(name.to_string()).or_insert_with(Object::new);
        }
        view
    }

    /// A plain (top-level) form over `res.partner` with the given view and
    /// values.
    fn test_form(view: ViewInfo, values: UpdateDict) -> Form {
        let env = test_env();
        let record = env.model("res.partner");
        Form {
            record,
            env,
            models_info: Object::new(),
            view: Arc::new(view),
            values,
            o2m: None,
        }
    }

    fn values_of(entries: &[(&str, Value)]) -> UpdateDict {
        let mut values = UpdateDict::new();
        for (key, value) in entries {
            values.insert(*key, UpdateValue::Value(value.clone()));
        }
        values
    }

    /// An `id`-only entry for an x2many value.
    fn id_entry(id: i64) -> UpdateDict {
        let mut vals = UpdateDict::new();
        vals.insert("id", UpdateValue::Value(v!(id)));
        vals
    }

    #[test]
    fn test_display_repr() {
        let form = test_form(build_view("<form/>", &[], &[]), UpdateDict::new());
        assert_eq!(format!("{form}"), "<Form res.partner()>");
    }

    #[test]
    fn test_get_scalar_and_missing_field() {
        let view = build_view("<form><field name=\"name\"/></form>", &[("name", "char")], &[]);
        let form = test_form(view, values_of(&[("name", v!("desk"))]));
        match form.get("name").unwrap() {
            AttrValue::Value(value) => assert_eq!(value, v!("desk")),
            _ => panic!("name should be a plain value"),
        }
        assert_eq!(form.get_value("name").unwrap(), v!("desk"));
        // an unknown field is the Python assert
        let err = form.get("nope").unwrap_err();
        assert!(err.to_string().contains("was not found in the view"), "{err}");
    }

    /// The many2one view of `test_get_many2one_browses`.
    fn m2o_view() -> ViewInfo {
        let mut view = build_view("<form><field name=\"partner_id\"/></form>", &[("partner_id", "many2one")], &[]);
        view.fields.insert(
            "partner_id".to_string(),
            FieldViewInfo::of(vals! {"type": "many2one", "relation": "res.partner"}),
        );
        view
    }

    #[test]
    fn test_get_many2one_browses() {
        // a real id browses to a singleton
        let form = test_form(m2o_view(), values_of(&[("partner_id", v!(7))]));
        match form.get("partner_id").unwrap() {
            AttrValue::Records(records) => assert_eq!(records.ids(), &[Id::Db(7)]),
            _ => panic!("partner_id should browse"),
        }
        // False/0 browse to an empty recordset, like `browse(False)`
        let form = test_form(m2o_view(), values_of(&[("partner_id", v!(false))]));
        match form.get("partner_id").unwrap() {
            AttrValue::Records(records) => assert!(records.is_empty()),
            _ => panic!("partner_id should browse"),
        }
    }

    #[test]
    fn test_get_x2m_proxies() {
        let mut view = build_view(
            "<form><field name=\"line_ids\"/><field name=\"tag_ids\"/></form>",
            &[("line_ids", "one2many"), ("tag_ids", "many2many")],
            &[],
        );
        view.fields.insert(
            "line_ids".to_string(),
            FieldViewInfo::of(vals! {"type": "one2many", "relation": "res.partner"}),
        );
        view.fields.insert(
            "tag_ids".to_string(),
            FieldViewInfo::of(vals! {"type": "many2many", "relation": "res.partner"}),
        );
        let mut values = UpdateDict::new();
        values.insert("line_ids", UpdateValue::O2M(O2MValue::new(vec![id_entry(1)]).unwrap()));
        values.insert("tag_ids", UpdateValue::M2M(M2MValue::new(vec![id_entry(2)]).unwrap()));
        let form = test_form(view, values);
        // recs()/m2m() hand out the proxies
        let o2m = form.recs("line_ids").unwrap();
        assert_eq!(o2m.len(&form).unwrap(), 1);
        assert_eq!(o2m.ids(&form).unwrap(), vec![X2MKey::Id(1)]);
        let m2m = form.m2m("tag_ids").unwrap();
        assert_eq!(m2m.len(&form).unwrap(), 1);
        // get() returns the same proxies
        assert!(matches!(form.get("line_ids").unwrap(), AttrValue::O2M(_)));
        assert!(matches!(form.get("tag_ids").unwrap(), AttrValue::M2M(_)));
        // a non-relational field is not a proxy
        assert!(form.recs("id").is_err());
        assert!(form.m2m("id").is_err());
    }

    #[test]
    fn test_get_modifier() {
        let view = build_view(
            "<form><field name=\"qty\"/><field name=\"name\"/></form>",
            &[("qty", "integer"), ("name", "char")],
            &[
                ("name", "readonly", "True"),
                ("qty", "invisible", "qty > 5"),
                ("qty", "required", "qty > 0"),
            ],
        );
        let form = test_form(view, values_of(&[("qty", v!(3))]));
        // literal expressions
        assert!(form.get_modifier("name", "readonly").unwrap());
        assert!(!form.get_modifier("name", "invisible").unwrap());
        // real expressions evaluated against the form values (safe_eval)
        assert!(!form.get_modifier("qty", "invisible").unwrap());
        assert!(form.get_modifier("qty", "required").unwrap());
        // an unknown modifier is False
        assert!(!form.get_modifier("qty", "column_invisible").unwrap());

        // bool-valued modifiers (the daterange post-processing writes bools)
        let mut view = build_view("<form/>", &[("start_date", "date")], &[]);
        view.modifiers
            .entry("start_date".to_string())
            .or_insert_with(Object::new)
            .insert("invisible".to_string(), v!(true));
        let form = test_form(view, UpdateDict::new());
        assert!(form.get_modifier("start_date", "invisible").unwrap());
    }

    #[test]
    fn test_get_modifier_inherits_from_o2m_parent() {
        // O2MForm._get_modifier: a sub-form field is readonly/invisible when
        // the parent's one2many field is (form.py:671)
        let mut parent_view = build_view(
            "<form><field name=\"line_ids\"/></form>",
            &[("line_ids", "one2many")],
            &[("line_ids", "readonly", "True")],
        );
        parent_view.fields.insert(
            "line_ids".to_string(),
            FieldViewInfo::of(vals! {"type": "one2many", "relation": "res.partner"}),
        );
        let mut parent_values = UpdateDict::new();
        parent_values.insert("line_ids", UpdateValue::O2M(O2MValue::empty()));
        let parent = test_form(parent_view, parent_values);

        let child_view = build_view("<form><field name=\"name\"/></form>", &[("name", "char")], &[]);
        let mut child = test_form(child_view, values_of(&[("name", v!("x"))]));
        child.o2m = Some(O2MSelfContext {
            field: "line_ids".to_string(),
            field_info: parent.view.fields.get("line_ids").unwrap().clone(),
            index: None,
        });
        // the sub-form field inherits readonly from the parent's field
        assert!(child.get_modifier_in(&[&parent], "name", "readonly", None, None).unwrap());
        // ... but `required` is not inherited (modifier != 'required')
        assert!(!child.get_modifier_in(&[&parent], "name", "required", None, None).unwrap());
        // the parent's own readonly expression still evaluates for itself
        assert!(parent.get_modifier("line_ids", "readonly").unwrap());
    }

    #[test]
    fn test_get_values_modes() {
        let view = build_view(
            "<form><field name=\"name\"/><field name=\"qty\"/><field name=\"note\"/></form>",
            &[("name", "char"), ("qty", "integer"), ("note", "text")],
            &[],
        );
        let mut values = UpdateDict::new();
        values.insert("name", UpdateValue::Value(v!("desk")));
        values.insert("qty", UpdateValue::Value(v!(2)));
        values.insert("note", UpdateValue::Value(v!("unchanged")));
        values.mark_changed("name");
        let form = test_form(view, values);

        // save/onchange only return the modified fields
        let save = form.get_save_values().unwrap();
        assert_eq!(save.len(), 1);
        assert_eq!(save.get("name"), Some(&v!("desk")));
        // all: everything
        let all = form.get_values_in(&[], "all", None, None, None, None).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all.get("note").cloned(), Some(v!("unchanged")));
        // an invalid mode is the Python assert
        let err = form.get_values_in(&[], "nope", None, None, None, None).unwrap_err();
        assert!(err.to_string().contains("assert mode in"), "{err}");
    }

    #[test]
    fn test_get_values_save_required() {
        // a required falsy value is refused in save mode (form.py:509)
        let view = build_view(
            "<form><field name=\"name\"/><field name=\"flag\"/><field name=\"note\"/></form>",
            &[("name", "char"), ("flag", "boolean"), ("note", "text")],
            &[
                ("name", "required", "True"),
                ("flag", "required", "True"),
                ("note", "required", "True"),
                ("note", "invisible", "True"),
            ],
        );
        let mut values = UpdateDict::new();
        values.insert("name", UpdateValue::Value(v!(false)));
        values.insert("flag", UpdateValue::Value(v!(false)));
        values.insert("note", UpdateValue::Value(v!(false)));
        values.mark_changed_iter(["name".to_string(), "flag".to_string(), "note".to_string()]);
        let form = test_form(view, values);
        // char: refused; boolean: allowed even though required; invisible:
        // allowed (the check is skipped for invisible fields)
        let err = form.get_save_values().unwrap_err();
        assert!(err.to_string().contains("name is a required field"), "{err}");
    }

    #[test]
    fn test_get_values_save_readonly_and_force_save() {
        // a readonly field is skipped unless its node carries force_save
        let view = build_view(
            "<form><field name=\"name\" force_save=\"1\"/><field name=\"qty\"/></form>",
            &[("name", "char"), ("qty", "integer")],
            &[("name", "readonly", "True"), ("qty", "readonly", "True")],
        );
        let mut values = UpdateDict::new();
        values.insert("name", UpdateValue::Value(v!("desk")));
        values.insert("qty", UpdateValue::Value(v!(2)));
        values.mark_changed_iter(["name".to_string(), "qty".to_string()]);
        let form = test_form(view, values);
        let save = form.get_save_values().unwrap();
        // name: readonly but force_save='1' - kept; qty: readonly - dropped
        assert_eq!(save.len(), 1);
        assert_eq!(save.get("name"), Some(&v!("desk")));
    }

    #[test]
    fn test_get_values_binary_without_content() {
        let view = build_view("<form><field name=\"data\"/></form>", &[("data", "binary")], &[]);
        let mut values = UpdateDict::new();
        // a dict without 'content' means "read, not modified": skipped
        values.insert("data", UpdateValue::Value(v!({"filename": "a.png"})));
        values.mark_changed("data");
        let form = test_form(view, values);
        assert!(form.get_save_values().unwrap().is_empty());
    }

    #[test]
    fn test_get_values_o2m_commands() {
        // an o2m field in save mode produces the commands of its value
        let mut subview = build_view("<form><field name=\"name\"/></form>", &[("name", "char")], &[]);
        subview.fields_spec.insert("name".to_string(), v!({}));
        let mut view = build_view("<form><field name=\"line_ids\"/></form>", &[("line_ids", "one2many")], &[]);
        view.fields.insert(
            "line_ids".to_string(),
            FieldViewInfo {
                info: vals! {"type": "one2many", "relation": "res.partner"},
                edition_view: Some(Arc::new(subview)),
            },
        );
        let mut values = UpdateDict::new();
        values.insert("line_ids", UpdateValue::O2M(O2MValue::new(vec![id_entry(1)]).unwrap()));
        values.mark_changed("line_ids");
        let form = test_form(view, values);
        let save = form.get_save_values().unwrap();
        // no change inside the line and nothing new: no command at all
        let commands = save.get("line_ids").unwrap().as_slice().unwrap();
        assert!(commands.is_empty(), "{commands:?}");
    }

    #[test]
    fn test_get_values_o2m_modified_line_commands() {
        // a modified line inside an o2m becomes an (UPDATE, id, values) command
        let mut subview = build_view("<form><field name=\"name\"/></form>", &[("name", "char")], &[]);
        subview.fields_spec.insert("name".to_string(), v!({}));
        let mut view = build_view("<form><field name=\"line_ids\"/></form>", &[("line_ids", "one2many")], &[]);
        view.fields.insert(
            "line_ids".to_string(),
            FieldViewInfo {
                info: vals! {"type": "one2many", "relation": "res.partner"},
                edition_view: Some(Arc::new(subview)),
            },
        );
        let mut values = UpdateDict::new();
        let mut o2m = O2MValue::new(vec![id_entry(1)]).unwrap();
        let mut changes = UpdateDict::new();
        changes.insert("name", UpdateValue::Value(v!("A")));
        changes.mark_changed("name");
        o2m.update(&X2MKey::Id(1), changes, &[]).unwrap();
        values.insert("line_ids", UpdateValue::O2M(o2m));
        values.mark_changed("line_ids");
        let form = test_form(view, values);
        let save = form.get_save_values().unwrap();
        let commands = save.get("line_ids").unwrap().as_slice().unwrap();
        assert_eq!(commands.len(), 1, "{commands:?}");
        let parts = commands[0].as_slice().unwrap();
        assert_eq!(parts[0], v!(Command::Update.code()));
        assert_eq!(parts[1], v!(1));
        let payload = parts[2].as_object().unwrap();
        assert_eq!(payload.get("name").cloned(), Some(v!("A")));
    }

    #[test]
    fn test_convert_read_to_form() {
        let subview = build_view("<form><field name=\"name\"/></form>", &[("name", "char")], &[]);
        let mut model_fields: IndexMap<String, FieldViewInfo> = IndexMap::new();
        model_fields.insert("name".to_string(), FieldViewInfo::of(vals! {"type": "char"}));
        model_fields.insert(
            "line_ids".to_string(),
            FieldViewInfo {
                info: vals! {"type": "one2many", "relation": "res.partner"},
                edition_view: Some(Arc::new(subview)),
            },
        );
        model_fields.insert("tag_ids".to_string(), FieldViewInfo::of(vals! {"type": "many2many"}));
        model_fields.insert(
            "partner_id".to_string(),
            FieldViewInfo::of(vals! {"type": "many2one", "relation": "res.partner"}),
        );
        model_fields.insert("deadline".to_string(), FieldViewInfo::of(vals! {"type": "datetime"}));
        model_fields.insert("start".to_string(), FieldViewInfo::of(vals! {"type": "date"}));
        model_fields.insert("qty".to_string(), FieldViewInfo::of(vals! {"type": "integer"}));

        let dt = chrono::NaiveDate::from_ymd_opt(2020, 1, 2)
            .unwrap()
            .and_hms_opt(3, 4, 5)
            .unwrap();
        let d = chrono::NaiveDate::from_ymd_opt(2021, 6, 7).unwrap();
        let values = vals!({
            "id": 7,
            "name": "desk",
            "line_ids": v!([v!({"id": 1, "name": "a"}), v!({"id": 2, "name": null})]),
            "tag_ids": v!([3, 4]),
            "partner_id": 9,
            "deadline": dt,
            "start": d,
            "qty": 2,
        });
        let result = convert_read_to_form(&values, &model_fields).unwrap();
        // scalars and the id pass through
        assert_eq!(result.get_value("id").unwrap().as_value(), Some(&v!(7)));
        assert_eq!(result.get_value("name").unwrap().as_value(), Some(&v!("desk")));
        assert_eq!(result.get_value("partner_id").unwrap().as_value(), Some(&v!(9)));
        assert_eq!(result.get_value("qty").unwrap().as_value(), Some(&v!(2)));
        // datetimes/dates become their server-format string
        assert_eq!(
            result.get_value("deadline").unwrap().as_value(),
            Some(&v!("2020-01-02 03:04:05"))
        );
        assert_eq!(result.get_value("start").unwrap().as_value(), Some(&v!("2021-06-07")));
        // an o2m with an edition view converts each record
        let o2m = result.get_o2m("line_ids").unwrap();
        assert_eq!(o2m.len(), 2);
        let line = o2m.get_vals(&X2MKey::Id(1)).unwrap();
        assert_eq!(line.get_value("name").unwrap().as_value(), Some(&v!("a")));
        // a m2m holds {'id': id} entries
        let m2m = result.get_m2m("tag_ids").unwrap();
        assert_eq!(m2m.keys(), vec![X2MKey::Id(3), X2MKey::Id(4)]);
        // an unknown field is the Python KeyError
        let values = vals!({"unknown_field": 1});
        let err = convert_read_to_form(&values, &model_fields).unwrap_err();
        assert!(err.to_string().contains("KeyError"), "{err}");
    }

    #[test]
    fn test_convert_read_to_form_o2m_without_edition_view() {
        let mut model_fields: IndexMap<String, FieldViewInfo> = IndexMap::new();
        model_fields.insert("line_ids".to_string(), FieldViewInfo::of(vals! {"type": "one2many"}));
        // falsy values behave like an empty iterable (`value or ()`)
        let values = vals!({"line_ids": false});
        let result = convert_read_to_form(&values, &model_fields).unwrap();
        assert!(result.get_o2m("line_ids").unwrap().is_empty());
        // plain ids become {'id': id_} entries
        let values = vals!({"line_ids": v!([5, 6])});
        let result = convert_read_to_form(&values, &model_fields).unwrap();
        let o2m = result.get_o2m("line_ids").unwrap();
        assert_eq!(o2m.keys(), vec![X2MKey::Id(5), X2MKey::Id(6)]);
        let line = o2m.get_vals(&X2MKey::Id(5)).unwrap();
        assert_eq!(line.get_value("id").unwrap().as_value(), Some(&v!(5)));
    }

    #[test]
    fn test_cleanup_from_default() {
        // falsy values are normalized per type
        assert!(matches!(cleanup_from_default("one2many", v!(false)).unwrap(), UpdateValue::O2M(_)));
        assert!(matches!(cleanup_from_default("many2many", null).unwrap(), UpdateValue::M2M(_)));
        assert_eq!(cleanup_from_default("integer", v!(false)).unwrap().as_value(), Some(&v!(0)));
        assert_eq!(cleanup_from_default("float", null).unwrap().as_value(), Some(&v!(0)));
        assert_eq!(cleanup_from_default("char", v!(false)).unwrap().as_value(), Some(&v!(false)));
        assert_eq!(cleanup_from_default("boolean", v!(false)).unwrap().as_value(), Some(&v!(false)));
        // a truthy value for an o2m is not supported
        let err = cleanup_from_default("one2many", v!([1])).unwrap_err();
        assert!(err.to_string().contains("NotImplementedError"), "{err}");
        // truthy datetimes/dates are formatted, everything else passes through
        let dt = chrono::NaiveDate::from_ymd_opt(2020, 1, 2).unwrap().and_hms_opt(0, 0, 0).unwrap();
        assert_eq!(
            cleanup_from_default("datetime", Value::Datetime(dt)).unwrap().as_value(),
            Some(&v!("2020-01-02 00:00:00"))
        );
        let d = chrono::NaiveDate::from_ymd_opt(2020, 1, 2).unwrap();
        assert_eq!(
            cleanup_from_default("date", Value::Date(d)).unwrap().as_value(),
            Some(&v!("2020-01-02"))
        );
        assert_eq!(cleanup_from_default("char", v!("x")).unwrap().as_value(), Some(&v!("x")));
    }

    #[test]
    fn test_get_static_context() {
        // literal keys/values are kept; computed values are dropped
        let result = get_static_context(
            "{'active_test': True, 'default_name': 'x', 'tz': tz_name, 'digits': [1, 2], 'nested': {'a': -1}}",
        )
        .unwrap();
        assert_eq!(result.get("active_test").cloned(), Some(v!(true)));
        assert_eq!(result.get("default_name").cloned(), Some(v!("x")));
        assert_eq!(result.get("digits").cloned(), Some(v!([1, 2])));
        assert_eq!(result.get("nested").cloned(), Some(v!({"a": -1})), "signed numbers are literals");
        assert!(!result.contains_key("tz"), "a name is not a literal");
        // a non-dict context is the Python assert
        let err = get_static_context("1 + 1").unwrap_err();
        assert!(err.to_string().contains("ast.Dict"), "{err}");
        // leading/trailing whitespace is stripped, like context_str.strip()
        let result = get_static_context("   {'lang': 'fr_FR'}  ").unwrap();
        assert_eq!(result.get("lang").cloned(), Some(v!("fr_FR")));
    }

    #[test]
    fn test_record_property_rejects_pending_changes() {
        let view = build_view("<form><field name=\"name\"/></form>", &[("name", "char")], &[]);
        let mut values = UpdateDict::new();
        values.insert("name", UpdateValue::Value(v!("desk")));
        values.mark_changed("name");
        let form = test_form(view, values);
        let err = form.record().unwrap_err();
        assert!(err.to_string().contains("pending changes"), "{err}");
    }

    /// The one-field view of `test_subform_routing_guards`.
    fn simple_view() -> ViewInfo {
        build_view("<form><field name=\"name\"/></form>", &[("name", "char")], &[])
    }

    #[tokio::test]
    async fn test_subform_routing_guards() {
        // the port routes the Python O2MForm overrides through the `*_in`
        // methods; the plain/sub variants refuse the wrong shape before doing
        // anything
        let mut plain = test_form(simple_view(), UpdateDict::new());
        let mut other = test_form(simple_view(), UpdateDict::new());
        // a plain form refuses the sub-form save
        assert!(plain.save_in(&mut other, &[]).await.is_err());
        // a sub-form-shaped form refuses the top-level save and modifier
        let mut sub = test_form(simple_view(), UpdateDict::new());
        sub.o2m = Some(O2MSelfContext {
            field: "line_ids".to_string(),
            field_info: FieldViewInfo::of(vals! {"type": "one2many", "relation": "res.partner"}),
            index: None,
        });
        assert!(sub.save().await.is_err());
        assert!(sub.get_modifier("name", "readonly").is_err());
        // exit(true): the body raised, nothing is saved
        assert!(sub.exit(true).await.is_ok());
    }

    #[test]
    fn test_cross_tree_append_keeps_subview_alive() {
        // _get_one2many_edition_view grafts the default sub-views into the
        // parent architecture with `node.append(subnode)` (form.py:301); the
        // port keeps the parsed sub-tree alive inside the view
        let parent = XmlTree::parse_str("<form><field name=\"line_ids\"/></form>").unwrap();
        let sub = XmlTree::parse_str("<list editable=\"bottom\"><field name=\"name\"/></list>").unwrap();
        let root = parent.root_element().unwrap();
        let subnode = sub.root_element().unwrap();
        root.append(subnode);
        let arch = serialize::tostring(&root).unwrap();
        assert!(arch.contains("<list editable=\"bottom\">"), "{arch}");
        assert!(arch.contains("line_ids"), "{arch}");
    }

    #[test]
    fn test_x2m_key_roundtrip() {
        assert_eq!(X2MKey::from_value(&v!(3)).unwrap(), X2MKey::Id(3));
        assert_eq!(
            X2MKey::from_value(&v!("virtual_0")).unwrap(),
            X2MKey::Virtual("virtual_0".to_string())
        );
        assert!(X2MKey::from_value(&v!("virtual_1")).unwrap().is_virtual());
        assert!(!X2MKey::Id(5).is_virtual());
        assert_eq!(X2MKey::Id(5).to_value(), v!(5));
        let err = X2MKey::from_value(&v!([1])).unwrap_err();
        assert!(err.to_string().contains("expected a record id"), "{err}");
    }
}
