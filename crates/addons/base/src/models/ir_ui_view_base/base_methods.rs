//! Port of the `Base` extension of `odoo/addons/base/models/ir_ui_view.py`
//! lines 2810-3404 (unit base-ir-ui-view-base): the view-loading services
//! (`get_views` / `get_view` / `_get_view` / `_get_view_cache` / the default
//! view generators) that every model inherits.
//!
//! Conventions of this port (see the module docs of the parent module):
//! - a view architecture crossing a method boundary is a string of serialized
//!   XML (`Value::Str`); the Python etree objects are built and serialized
//!   inside the methods that need them;
//! - `_get_view` returns `(arch, view_id)` as a two-element `Value` array,
//!   like the RPC layer returns a recordset (as ids).

use odoo::prelude::*;

use odoo_orm::fields::{FieldArgs, FieldDef, FieldType};
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;
use odoo_tools::sql::{SQL, SqlArg};
use odoo_tools::xml_utils::serialize::tostring;
use odoo_tools::xml_utils::tree::{XmlTree, XmlNode};
use odoo_tools::xml_utils::xpath::xpath_elements;

use odoo_orm::method;

use super::DATE_NAME;

/// `_logger = logging.getLogger(__name__)` -- the logger of ir_ui_view.py.
fn logger() -> odoo::logging::Logger {
    odoo::logging::Logger::new("odoo.addons.base.models.ir_ui_view")
}

/// Bind the `**options` tail of a method's arguments into one object
/// (Python: the `**options` parameter collects the remaining keyword
/// arguments; extra positional arguments raise `TypeError`).
fn options_from(p: &mut Params) -> OdooResult<Object> {
    let (extra_args, options) = p.remaining();
    if !extra_args.is_empty() {
        return Err(OdooError::internal(format!(
            "got {} unexpected positional argument(s)",
            extra_args.len()
        )));
    }
    Ok(options)
}

/// Bind an optional view id argument: `False` / `None` mean "no id given",
/// like the Python call sites (`view_id=False`).
fn optional_view_id(value: &Value) -> OdooResult<Option<i64>> {
    match value {
        Value::Null | Value::Bool(false) => Ok(None),
        value => value
            .to_i64()
            .map(Some)
            .ok_or_else(|| OdooError::internal(format!("invalid view id {}", value.py_repr()))),
    }
}

/// `_get_view_field_attributes()` (ir_ui_view.py:3289): the field attributes
/// the web client needs to load the views.
pub const VIEW_FIELD_ATTRIBUTES: &[&str] = &[
    "change_default",
    "context",
    "currency_field",
    "definition_record",
    "definition_record_field",
    "digits",
    "min_display_digits",
    "domain",
    "exportable",
    "aggregator",
    "groups",
    "help",
    "model_field",
    "name",
    "readonly",
    "related",
    "relation",
    "relation_field",
    "required",
    "searchable",
    "selection",
    "size",
    "sortable",
    "store",
    "string",
    "translate",
    "trim",
    "type",
    "groupable",
    "falsy_value_label",
    "group_expand",
];

//
// XML builders -- the `lxml.builder.E` calls of the Python source.
//

/// Create an element with one attribute (`E.tag(attr=value)`).
fn el_with<'d>(tree: &'d XmlTree, tag: &str, attr: (&str, &str)) -> XmlNode<'d> {
    let node = tree.create_element(tag);
    node.set(attr.0, attr.1);
    node
}

/// `E.field(name=fname)`.
fn field_el<'d>(tree: &'d XmlTree, fname: &str) -> XmlNode<'d> {
    el_with(tree, "field", ("name", fname))
}

/// Append an `E.field(name=fname)` to a group.
fn append_field(tree: &XmlTree, group: XmlNode, fname: &str) {
    group.append(field_el(tree, fname));
}

//
// Field description helpers -- the `_description_*` properties the default
// views need. The conventions match `fields_get` (models_fields_access.rs):
// an unset `store` means the Python class default `True`.
//

/// `Field._description_searchable` (fields.py:1030): `bool(store or search or
/// compute_sql)`; the port has no `compute_sql`.
fn field_searchable(field: &FieldDef) -> bool {
    field.store.unwrap_or(true) || field.search.is_some()
}

/// `Field._description_groupable` (fields.py:1050), shortcut only: the heavy
/// path (`_read_group_groupby`) belongs to unit orm-search. Binary fields are
/// never groupable (fields_binary.py:50).
fn field_groupable(field: &FieldDef) -> bool {
    if matches!(field.ty, FieldType::Binary | FieldType::Image) {
        return false;
    }
    field.column_type().is_some() && field.store.unwrap_or(true)
}

//
// Ret helpers.
//

/// A `Ret` that must carry a value (`null` for `None`).
fn ret_into_value(ret: Ret) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(null),
        Ret::Records(_) => Err(OdooError::internal("expected a value, got a recordset")),
    }
}

/// A `Ret` that must carry a view architecture string.
fn ret_into_arch_string(ret: Ret) -> OdooResult<String> {
    let value = ret_into_value(ret)?;
    value.as_str().map(str::to_string).ok_or_else(|| {
        OdooError::internal(format!("expected an arch string, got {}", value.py_repr()))
    })
}

/// A `Ret` carrying a view id (`False` when there is none), like the Python
/// `default_view` returns `search(...).id`.
fn ret_into_view_id(ret: Ret) -> OdooResult<Option<i64>> {
    match ret {
        Ret::Value(value) => optional_view_id(&value),
        Ret::Records(records) => Ok(records.ids().first().and_then(Id::as_i64)),
        Ret::None => Ok(None),
    }
}

//
// The `models` dict of `get_views` / `_get_view_fields`: `{model: [fields]}`,
// with set semantics on the field lists (Python holds sets there).
//

/// `models.setdefault(model, set()).update(model_fields)`.
fn models_update(models: &mut Object, model: &str, fields: impl IntoIterator<Item = String>) {
    match models.get_mut(model) {
        Some(Value::Array(items)) => {
            for field in fields {
                if !items.iter().any(|item| item.as_str() == Some(field.as_str())) {
                    items.push(Value::from(field));
                }
            }
        }
        _ => {
            models.insert(
                model.to_string(),
                Value::from_vec(fields.into_iter().map(Value::from).collect::<Vec<_>>()),
            );
        }
    }
}

/// The `{model: [fields]}` dict as a `Value`.
fn models_to_value(models: &Object) -> Value {
    Value::Object(models.clone())
}

// ---------------------------------------------------------------------------
// Methods, in the order of the Python file.
// ---------------------------------------------------------------------------

method! {
    /// `_get_access_action(access_uid=None, force_website=False)`
    /// (ir_ui_view.py:2815): return an action to open the document. This
    /// method is meant to be overridden in addons that want to give specific
    /// access to the document. By default, it opens the formview of the
    /// document.
    pub async fn _get_access_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let access_uid: Option<i64> = p.opt("access_uid")?;
        let _force_website: Option<bool> = p.opt("force_website")?;
        p.done()?;
        recs.ensure_one()?;
        let mut kw = Object::new();
        kw.insert("access_uid".to_string(), access_uid.map(Value::from).unwrap_or(null));
        recs.call("get_record_default_action", &[], &kw).await
    }
}

method! {
    /// `get_empty_list_help(help_message)` (ir_ui_view.py:2830): hook method
    /// to customize the help message in empty list/kanban views. By default,
    /// it returns the help received as parameter.
    pub async fn get_empty_list_help(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let Some(help_message): Option<String> = p.opt("help_message")? else {
            return Err(OdooError::internal(
                "get_empty_list_help() missing 1 required positional argument: 'help_message'",
            ));
        };
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::from(help_message)))
    }
}

method! {
    /// `view_header_get(view_id, view_type)` (ir_ui_view.py:2845): override
    /// this method if you need a window title that depends on the context.
    /// The base implementation returns `False`.
    pub async fn view_header_get(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _view_id: Option<Value> = p.opt("view_id")?;
        let _view_type: Option<String> = p.opt("view_type")?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `_get_default_form_view()` (ir_ui_view.py:2849): generates a default
    /// single-line form view using all fields of the current model. Returns
    /// the form view as serialized XML (Python: an lxml document).
    pub async fn _get_default_form_view(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let tree = XmlTree::new();
        let form = tree.create_element("form");
        let sheet = tree.create_element("sheet");
        sheet.set("string", recs.class().description());
        let mut main_group = tree.create_element("group");
        let mut left_group = tree.create_element("group");
        let mut right_group = tree.create_element("group");
        for (fname, field) in recs.class().fields.iter() {
            // Python: `if fname in models.MAGIC_COLUMNS or (fname ==
            // 'display_name' and field.readonly)`
            if odoo_orm::models_write::MAGIC_COLUMNS.contains(&fname.as_str())
                || (fname == "display_name" && field.readonly.is_some_and(|readonly| readonly))
            {
                continue;
            }
            // Python: `elif field.type == "binary" and not
            // isinstance(field, fields.Image) and not field.store` -- the
            // port's Image is its own FieldType variant.
            if matches!(field.ty, FieldType::Binary) && !field.store.unwrap_or(true) {
                continue;
            }
            if matches!(field.ty, FieldType::One2many | FieldType::Many2many | FieldType::Text | FieldType::Html) {
                // append to sheet left and right group if needed
                if !left_group.is_empty() {
                    main_group.append(left_group);
                    left_group = tree.create_element("group");
                }
                if !right_group.is_empty() {
                    main_group.append(right_group);
                    right_group = tree.create_element("group");
                }
                if !main_group.is_empty() {
                    sheet.append(main_group);
                    main_group = tree.create_element("group");
                }
                // add an oneline group for field type 'one2many',
                // 'many2many', 'text', 'html'
                let group = tree.create_element("group");
                append_field(&tree, group, fname);
                sheet.append(group);
            } else if left_group.len() > right_group.len() {
                append_field(&tree, right_group, fname);
            } else {
                append_field(&tree, left_group, fname);
            }
        }
        if !left_group.is_empty() {
            main_group.append(left_group);
        }
        if !right_group.is_empty() {
            main_group.append(right_group);
        }
        sheet.append(main_group);
        let separators = tree.create_element("group");
        separators.append(tree.create_element("separator"));
        sheet.append(separators);
        form.append(sheet);
        Ok(Ret::Value(Value::from(tostring(&form)?)))
    }
}

method! {
    /// `_get_default_search_view()` (ir_ui_view.py:2892): generates a
    /// single-field search view, based on _rec_name.
    pub async fn _get_default_search_view(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let tree = XmlTree::new();
        let search = el_with(&tree, "search", ("string", recs.class().description()));
        search.append(field_el(&tree, recs._rec_name_fallback()));
        Ok(Ret::Value(Value::from(tostring(&search)?)))
    }
}

method! {
    /// `_get_default_list_view()` (ir_ui_view.py:2902): generates a
    /// single-field list view, based on _rec_name.
    pub async fn _get_default_list_view(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let tree = XmlTree::new();
        let list = el_with(&tree, "list", ("string", recs.class().description()));
        list.append(field_el(&tree, recs._rec_name_fallback()));
        Ok(Ret::Value(Value::from(tostring(&list)?)))
    }
}

method! {
    /// `_get_default_pivot_view()` (ir_ui_view.py:2912): generates an empty
    /// pivot view.
    pub async fn _get_default_pivot_view(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let tree = XmlTree::new();
        let pivot = el_with(&tree, "pivot", ("string", recs.class().description()));
        Ok(Ret::Value(Value::from(tostring(&pivot)?)))
    }
}

method! {
    /// `_get_default_kanban_view()` (ir_ui_view.py:2921): generates a
    /// single-field kanban view, based on _rec_name.
    pub async fn _get_default_kanban_view(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let tree = XmlTree::new();
        let card = tree.create_element("t");
        card.set("t-name", "card");
        card.append(field_el(&tree, recs._rec_name_fallback()));
        let templates = tree.create_element("templates");
        templates.append(card);
        let kanban = el_with(&tree, "kanban", ("string", recs.class().description()));
        kanban.append(templates);
        Ok(Ret::Value(Value::from(tostring(&kanban)?)))
    }
}

method! {
    /// `_get_default_graph_view()` (ir_ui_view.py:2934): generates a
    /// single-field graph view, based on _rec_name.
    pub async fn _get_default_graph_view(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let tree = XmlTree::new();
        let graph = el_with(&tree, "graph", ("string", recs.class().description()));
        graph.append(field_el(&tree, recs._rec_name_fallback()));
        Ok(Ret::Value(Value::from(tostring(&graph)?)))
    }
}

method! {
    /// `_get_default_calendar_view()` (ir_ui_view.py:2944): generates a
    /// default calendar view by trying to infer calendar fields from a number
    /// of pre-set attribute names.
    pub async fn _get_default_calendar_view(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let tree = XmlTree::new();
        let view = el_with(&tree, "calendar", ("string", recs.class().description()));
        view.append(field_el(&tree, recs._rec_name_fallback()));

        // `set_first_of(seq, in_, to)`: sets the first value of `seq` also
        // found in `in_` (and searchable) as the `to` attribute of `view`.
        if !set_first_of(&[DATE_NAME, "date", "date_start", "x_date", "x_date_start"], recs.class(), &view, "date_start") {
            return Err(OdooError::user("Insufficient fields for Calendar View!"));
        }

        set_first_of(&["user_id", "partner_id", "x_user_id", "x_partner_id"], recs.class(), &view, "color");

        set_first_of(&["date_stop", "date_end", "x_date_stop", "x_date_end"], recs.class(), &view, "date_stop");

        Ok(Ret::Value(Value::from(tostring(&view)?)))
    }
}

/// The `set_first_of` closure of `_get_default_calendar_view`.
fn set_first_of(seq: &[&str], class: &odoo_orm::model_class::ModelClass, view: &XmlNode, to: &str) -> bool {
    for item in seq {
        if let Some(field) = class.fields.get(*item) {
            if field_searchable(field) {
                view.set(to, item);
                return true;
            }
        }
    }
    false
}

method! {
    /// `get_views(views, options=None)` (ir_ui_view.py:2981): returns the
    /// fields_views of given views, along with the fields of the current
    /// model, and optionally its filters for the given action.
    pub async fn get_views(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let Some(views_value): Option<Value> = p.opt("views")? else {
            return Err(OdooError::internal(
                "get_views() missing 1 required positional argument: 'views'",
            ));
        };
        let options: Object = p
            .opt::<Value>("options")?
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default();
        p.done()?;

        // result['views'] = {v_type: self.get_view(v_id, v_type, **options)}
        let pairs = views_value
            .as_slice()
            .ok_or_else(|| OdooError::internal("get_views() expects a list of [view_id, view_type] pairs"))?;
        let mut views_result = Object::new();
        for pair in pairs {
            let items = pair
                .as_slice()
                .filter(|items| items.len() == 2)
                .ok_or_else(|| OdooError::internal("get_views() expects a list of [view_id, view_type] pairs"))?;
            let view_id = optional_view_id(&items[0])?;
            let Value::Str(v_type) = &items[1] else {
                return Err(OdooError::internal("get_views() expects a list of [view_id, view_type] pairs"));
            };
            let ret = recs
                .call(
                    "get_view",
                    &[view_id.map(Value::from).unwrap_or(null), Value::from(v_type.as_str())],
                    &options,
                )
                .await?;
            let view = ret_into_value(ret)?;
            views_result.insert(v_type.to_string(), view);
        }

        // collect the models of every view: `for model, model_fields in
        // view.pop('models').items(): models.setdefault(model, set()).update(model_fields)`
        let mut models = Object::new();
        for (_, view) in views_result.iter_mut() {
            let view_obj = view
                .as_object_mut()
                .ok_or_else(|| OdooError::internal("get_view() did not return a dict"))?;
            let models_value = view_obj
                .shift_remove("models")
                .ok_or_else(|| OdooError::internal("KeyError: 'models'"))?;
            let models_obj = models_value
                .as_object()
                .ok_or_else(|| OdooError::internal("KeyError: 'models'"))?;
            for (model, model_fields) in models_obj {
                let fields = model_fields
                    .as_slice()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string);
                models_update(&mut models, model, fields);
            }
        }

        // result['models'][model] = {"fields": env[model].fields_get(...)}
        let attributes: Vec<String> = VIEW_FIELD_ATTRIBUTES.iter().map(|attr| attr.to_string()).collect();
        let mut models_result = Object::new();
        for (model, model_fields) in &models {
            let allfields: Vec<String> = model_fields
                .as_slice()
                .map(|items| items.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default();
            let mut kw = Object::new();
            kw.insert("allfields".to_string(), Value::from_vec(allfields.iter().map(|f| Value::from(f.as_str())).collect::<Vec<Value>>()));
            kw.insert(
                "attributes".to_string(),
                Value::from_vec(attributes.iter().map(|a| Value::from(a.as_str())).collect::<Vec<Value>>()),
            );
            let ret = recs.model(model).call("fields_get", &[], &kw).await?;
            let fields = ret_into_value(ret)?;
            models_result.insert(model.clone(), v!({"fields": fields}));
        }

        // Add related action information if asked
        if options.get("toolbar").is_some_and(|value| value.is_truthy()) {
            for (_, view) in views_result.iter_mut() {
                if let Some(view_obj) = view.as_object_mut() {
                    view_obj.insert("toolbar".to_string(), Value::object());
                }
            }
            let ret = recs
                .model("ir.actions.actions")
                .call("get_bindings", &[Value::from(recs.model_name())], &Object::new())
                .await?;
            let bindings = ret_into_value(ret)?;
            for (action_type, key) in [("report", "print"), ("action", "action")] {
                let actions = bindings.get(action_type).and_then(Value::as_slice).unwrap_or(&[]).to_vec();
                for action in actions {
                    let view_types: Vec<String> = match action.get("binding_view_types").and_then(Value::as_str) {
                        Some(binding_view_types) => binding_view_types.split(',').map(str::to_string).collect(),
                        None => views_result.keys().cloned().collect(),
                    };
                    for view_type in view_types {
                        if let Some(Value::Object(view_obj)) = views_result.get_mut(&view_type) {
                            let toolbar = view_obj.entry("toolbar".to_string()).or_insert_with(Value::object);
                            if let Value::Object(toolbar_obj) = toolbar {
                                let bucket = toolbar_obj.entry(key.to_string()).or_insert_with(Value::array);
                                if let Value::Array(items) = bucket {
                                    items.push(action.clone());
                                }
                            }
                        }
                    }
                }
            }
        }

        if options.get("load_filters").is_some_and(|value| value.is_truthy())
            && views_result.contains_key("search")
        {
            let mut args_filters = vec![Value::from(recs.model_name())];
            for option in ["action_id", "embedded_action_id", "embedded_parent_res_id"] {
                args_filters.push(options.get(option).cloned().unwrap_or(null));
            }
            let ret = recs.model("ir.filters").call("get_filters", &args_filters, &Object::new()).await?;
            let filters = ret_into_value(ret)?;
            if let Some(Value::Object(search)) = views_result.get_mut("search") {
                search.insert("filters".to_string(), filters);
            }
        }

        // Assemble the result, keeping the Python key order: views, models
        let mut result = Object::new();
        result.insert("views".to_string(), Value::Object(views_result));
        result.insert("models".to_string(), Value::Object(models_result));
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_get_view(view_id=None, view_type='form', **options)` (ir_ui_view.py:3054):
    /// get the model view combined architecture (the view along all its
    /// inheriting views). Returns `(arch, view_id)` -- the architecture as a
    /// serialized XML string, and the id of the view used (`None` for a
    /// default view; Python returns the view recordset).
    pub async fn _get_view(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let view_id: Option<i64> = p.opt("view_id")?;
        let view_type: String = p.get("view_type", "form".to_string())?;
        // Python accepts and ignores the options here (**options); the
        // remaining keyword arguments must still be valid ones.
        let _options = options_from(&mut p)?;

        let ir_ui_view = recs.model("ir.ui.view").sudo(true);

        // try to find a view_id if none provided
        let mut view_id = view_id;
        if view_id.is_none() {
            // <view_type>_view_ref in context can be used to override the default view
            let view_ref_key = format!("{view_type}_view_ref");
            let view_ref = recs.env().context().get(&view_ref_key).and_then(Value::as_str).map(str::to_string);
            if let Some(view_ref) = view_ref {
                if let Some((module, name)) = view_ref.split_once('.') {
                    let sql = SQL::format(
                        "SELECT res_id FROM ir_model_data WHERE model='ir.ui.view' AND module=%s AND name=%s",
                        [SqlArg::from(Value::from(module)), SqlArg::from(Value::from(name))],
                    )?;
                    let rows = recs.env().execute_query(&sql).await?;
                    if let Some(row) = rows.first() {
                        if let Some(res_id) = row.first().and_then(Value::as_i64) {
                            view_id = Some(res_id);
                        }
                    }
                } else {
                    logger().warning(format!(
                        "{} requires a fully-qualified external id (got: {} for model {}). \
                         Please use the complete `module.view_id` form instead.",
                        Value::from(view_ref_key.as_str()).py_repr(),
                        Value::from(view_ref.as_str()).py_repr(),
                        recs.model_name(),
                    ));
                }
            }

            if view_id.is_none() {
                // otherwise try to find the lowest priority matching ir.ui.view
                let ret = ir_ui_view
                    .call(
                        "default_view",
                        &[Value::from(recs.model_name()), Value::from(view_type.as_str())],
                        &Object::new(),
                    )
                    .await?;
                view_id = ret_into_view_id(ret)?;
            }
        }

        if let Some(id) = view_id {
            // read the view with inherited views applied
            let view = ir_ui_view.browse(vec![Id::Db(id)]);
            let ret = view.call("_get_combined_arch", &[], &Object::new()).await?;
            let arch = ret_into_arch_string(ret)?;
            Ok(Ret::Value(v!([arch, id])))
        } else {
            // fallback on default views methods if no ir.ui.view could be found
            let view = ir_ui_view.browse(());
            let method = format!("_get_default_{view_type}_view");
            let arch = match recs.call(&method, &[], &Object::new()).await {
                Ok(ret) => ret_into_arch_string(ret)?,
                // Python: `except AttributeError: raise UserError(...)`
                Err(err) if err.to_string().contains("has no attribute") => {
                    return Err(OdooError::user(format!(
                        "No default view of type '{view_type}' could be found!"
                    )));
                }
                Err(err) => return Err(err),
            };
            let _ = view;
            Ok(Ret::Value(v!([arch, null])))
        }
    }
}

method! {
    /// `_get_view_postprocessed(view, arch, **options)` (ir_ui_view.py:3116):
    /// get the post-processed view architecture and the corresponding fields,
    /// through the view's `postprocess_and_fields`. `view` is the id of the
    /// `ir.ui.view` record (Python passes the recordset), `arch` the
    /// architecture string; returns `(arch, models)`.
    pub async fn _get_view_postprocessed(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let view_id: Option<i64> = p.opt("view")?;
        let Some(arch): Option<String> = p.opt("arch")? else {
            return Err(OdooError::internal(
                "_get_view_postprocessed() missing 1 required positional argument: 'arch'",
            ));
        };
        let options = options_from(&mut p)?;

        let view = match view_id {
            Some(id) => recs.env().model("ir.ui.view").browse(vec![Id::Db(id)]),
            None => recs.env().model("ir.ui.view").browse(()),
        };
        let mut kw = options;
        kw.insert("model".to_string(), Value::from(recs.model_name()));
        let ret = view
            .call("postprocess_and_fields", &[Value::from(arch.as_str())], &kw)
            .await?;
        let pair = ret_into_value(ret)?;
        let parts = pair
            .as_slice()
            .filter(|parts| parts.len() == 2)
            .ok_or_else(|| OdooError::internal("postprocess_and_fields() did not return (arch, models)"))?
            .to_vec();
        Ok(Ret::Value(Value::from((parts[0].clone(), parts[1].clone()))))
    }
}

method! {
    /// `_get_view_cache_key(view_id=None, view_type='form', **options)`
    /// (ir_ui_view.py:3140): get the key to use for caching `_get_view_cache`.
    /// This method is meant to be overriden by models needing additional keys.
    pub async fn _get_view_cache_key(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let view_id: Option<i64> = p.opt("view_id")?;
        let view_type: String = p.get("view_type", "form".to_string())?;
        let options = options_from(&mut p)?;

        let lang = recs.env().lang().await?;
        let mut key = vec![
            view_id.map(Value::from).unwrap_or(null),
            Value::from(view_type.as_str()),
            options.get("mobile").cloned().unwrap_or(null),
            lang.map(Value::from).unwrap_or(null),
        ];
        for (key_part, value) in recs.env().context() {
            if key_part.ends_with("_view_ref") {
                key.push(Value::from(key_part.as_str()));
                key.push(value.clone());
            }
        }
        Ok(Ret::Value(Value::Array(key)))
    }
}

method! {
    /// `_get_view_cache(view_id=None, view_type='form', **options)`
    /// (ir_ui_view.py:3167): get the view information ready to be cached (the
    /// postprocessed view, including inherited views, for all groups).
    pub async fn _get_view_cache(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let view_id: Option<i64> = p.opt("view_id")?;
        let view_type: String = p.get("view_type", "form".to_string())?;
        let options = options_from(&mut p)?;

        // Get the view arch and all other attributes describing the
        // composition of the view (Python: `arch, view = self._get_view(...)`)
        let ret = recs
            .call(
                "_get_view",
                &[view_id.map(Value::from).unwrap_or(null), Value::from(view_type.as_str())],
                &options,
            )
            .await?;
        let pair = ret_into_value(ret)?;
        let parts = pair
            .as_slice()
            .filter(|parts| parts.len() == 2)
            .ok_or_else(|| OdooError::internal("_get_view() did not return (arch, view)"))?
            .to_vec();
        let arch = parts[0]
            .as_str()
            .ok_or_else(|| OdooError::internal("_get_view() did not return an arch string"))?
            .to_string();
        let view_id_value = parts[1].clone();

        // Apply post processing, groups and modifiers etc...
        // (Python: `arch, models = self._get_view_postprocessed(view, arch, **options)`)
        let ret = recs
            .call(
                "_get_view_postprocessed",
                &[view_id_value.clone(), Value::from(arch.as_str())],
                &options,
            )
            .await?;
        let pair = ret_into_value(ret)?;
        let parts = pair
            .as_slice()
            .filter(|parts| parts.len() == 2)
            .ok_or_else(|| OdooError::internal("_get_view_postprocessed() did not return (arch, models)"))?
            .to_vec();
        let arch = parts[0]
            .as_str()
            .ok_or_else(|| OdooError::internal("_get_view_postprocessed() did not return an arch string"))?
            .to_string();
        let models_value = parts[1].clone();

        // models = self._get_view_fields(view_type or view.type, models) --
        // `view_type or view.type`: with an empty view_type, the type of the
        // view record found by `_get_view` is used (False when there is none).
        let effective_view_type = if !view_type.is_empty() {
            Value::from(view_type.as_str())
        } else {
            match &view_id_value {
                Value::Null | Value::Bool(false) => Value::Bool(false),
                id => {
                    let id = optional_view_id(id)?;
                    let view = recs.env().model("ir.ui.view").browse(id.map(Id::Db).into_iter().collect::<Vec<_>>());
                    if view.is_empty() {
                        Value::Bool(false)
                    } else {
                        view.get("type").await?
                    }
                }
            }
        };
        let ret = recs
            .call("_get_view_fields", &[effective_view_type, models_value], &Object::new())
            .await?;
        let models_value = ret_into_value(ret)?;

        let mut result = Object::new();
        result.insert("arch".to_string(), Value::from(arch));
        // TODO: only `web_studio` seems to require this. I guess this is acceptable to keep it.
        result.insert("id".to_string(), view_id_value);
        // TODO: only `web_studio` seems to require this. But this one on the other hand should be eliminated:
        // you just called `get_views` for that model, so obviously the web client already knows the model.
        result.insert("model".to_string(), Value::from(recs.model_name()));
        // Set a frozendict and tuple for the field list to make sure the value in cache cannot be updated.
        // (the port keeps the plain dict/list shapes; Python wraps them in frozendict)
        result.insert("models".to_string(), models_value);
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `get_view(view_id=None, view_type='form', **options)` (ir_ui_view.py:3214):
    /// get the detailed composition of the requested view like model, view
    /// architecture. The return of the method can only depend on the
    /// requested view types, access rights (views or other records), view
    /// access rules, options, context lang and TYPE_view_ref (other context
    /// values cannot be used).
    pub async fn get_view(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let view_id: Option<i64> = p.opt("view_id")?;
        let view_type: String = p.get("view_type", "form".to_string())?;
        let options = options_from(&mut p)?;

        recs.browse(()).check_access("read").await?;

        // result = dict(self._get_view_cache(view_id, view_type, **options))
        let ret = recs
            .call(
                "_get_view_cache",
                &[view_id.map(Value::from).unwrap_or(null), Value::from(view_type.as_str())],
                &options,
            )
            .await?;
        let mut result = ret_into_value(ret)?
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("_get_view_cache() did not return a dict"))?;

        // node = etree.fromstring(result['arch'])
        // node = self.env['ir.ui.view']._postprocess_access_rights(node)
        // node = self.env['ir.ui.view']._postprocess_debug(node)
        // result['arch'] = etree.tostring(node, encoding="unicode").replace('\t', '')
        // -- the arch travels as a string through the dynamic calls (the
        // port's convention; see the module docs).
        let arch = result
            .get("arch")
            .and_then(Value::as_str)
            .ok_or_else(|| OdooError::internal("_get_view_cache() did not return an arch"))?
            .to_string();
        let ret = recs
            .model("ir.ui.view")
            .call("_postprocess_access_rights", &[Value::from(arch.as_str())], &Object::new())
            .await?;
        let arch = ret_into_arch_string(ret)?;
        let ret = recs
            .model("ir.ui.view")
            .call("_postprocess_debug", &[Value::from(arch.as_str())], &Object::new())
            .await?;
        let arch = ret_into_arch_string(ret)?;
        result.insert("arch".to_string(), Value::from(arch.replace('\t', "")));

        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_get_view_fields(view_type, models)` (ir_ui_view.py:3255): returns
    /// the field names required by the web client to load the views according
    /// to the view type. The method is meant to be overridden by modules
    /// extending web client features and requiring additional fields.
    /// `models` is the `{model: [fields]}` dict of the view.
    pub async fn _get_view_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let Some(view_type): Option<String> = p.opt("view_type")? else {
            return Err(OdooError::internal(
                "_get_view_fields() missing 1 required positional argument: 'view_type'",
            ));
        };
        let models_value: Value = p.opt("models")?.unwrap_or_else(Value::object);
        p.done()?;

        let mut models = models_value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("_get_view_fields() expects models as a dict"))?;
        get_view_fields_impl(recs, &view_type, &mut models).await?;
        Ok(Ret::Value(models_to_value(&models)))
    }
}

/// The body of `_get_view_fields`, on the typed `{model: [fields]}` dict.
async fn get_view_fields_impl(recs: &Records, view_type: &str, models: &mut Object) -> OdooResult<()> {
    if matches!(view_type, "kanban" | "list" | "form") {
        let model_names: Vec<String> = models.keys().cloned().collect();
        for model in model_names {
            models_update(models, &model, ["id".to_string()]);
            if recs.env().model(&model).class().fields.contains_key("write_date") {
                models_update(models, &model, ["write_date".to_string()]);
            }
        }
    } else if view_type == "search" {
        // Python replaces the entry with `list(self._fields.keys())`
        let names: Vec<Value> = recs.class().fields.keys().map(|name| Value::from(name.as_str())).collect();
        models.insert(recs.model_name().to_string(), Value::Array(names));
    } else if matches!(view_type, "graph" | "pivot") {
        // Python: `models[self._name].union(...)` -- `set.union` returns a new
        // set and the result is never assigned back (a no-op in the Python
        // source, kept for parity): the key lookup must exist, and the union
        // of the matching field names is computed and discarded.
        if !models.contains_key(recs.model_name()) {
            return Err(OdooError::internal(format!("KeyError: {:?}", recs.model_name())));
        }
        let extra: Vec<Value> = recs
            .class()
            .fields
            .iter()
            .filter(|(_, field)| match view_type {
                "graph" => matches!(field.ty, FieldType::Integer | FieldType::Float),
                _ => field_groupable(field),
            })
            .map(|(name, _)| Value::from(name.as_str()))
            .collect();
        let _ = extra;
    }
    Ok(())
}

method! {
    /// `_get_view_field_attributes()` (ir_ui_view.py:3280): returns the field
    /// attributes required by the web client to load the views.
    pub async fn _get_view_field_attributes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::from_vec(
            VIEW_FIELD_ATTRIBUTES.iter().map(|attr| Value::from(*attr)).collect::<Vec<_>>(),
        )))
    }
}

method! {
    /// `get_formview_id(access_uid=None)` (ir_ui_view.py:3296): return a view
    /// id to open the document `self` with. This method is meant to be
    /// overridden in addons that want to give specific view ids for example.
    /// Optional access_uid holds the user that would access the form view id
    /// different from the current environment user. The base returns `False`.
    pub async fn get_formview_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _access_uid: Option<i64> = p.opt("access_uid")?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `get_record_default_action(access_uid=None)` (ir_ui_view.py:3307):
    /// return an action to open the document `self`. This method is meant to
    /// be overridden in addons that want to give specific view ids for
    /// example. An optional access_uid holds the user that will access the
    /// document that could be different from the current user.
    pub async fn get_record_default_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let access_uid: Option<i64> = p.opt("access_uid")?;
        p.done()?;
        let mut kw = Object::new();
        kw.insert("access_uid".to_string(), access_uid.map(Value::from).unwrap_or(null));
        let ret = recs.sudo(true).call("get_formview_id", &[], &kw).await?;
        let view_id = ret_into_value(ret)?;

        let mut action = Object::new();
        action.insert("type".to_string(), v!("ir.actions.act_window"));
        action.insert("res_model".to_string(), Value::from(recs.model_name()));
        action.insert("views".to_string(), v!([v!([view_id, "form"])]));
        action.insert("target".to_string(), v!("current"));
        let res_id = recs.id().ok().and_then(|id| id.as_i64());
        action.insert("res_id".to_string(), res_id.map(Value::from).unwrap_or(null));
        action.insert("context".to_string(), Value::Object(recs.env().context().clone()));
        Ok(Ret::Value(Value::Object(action)))
    }
}

method! {
    /// `_get_records_action(**kwargs)` (ir_ui_view.py:3324): return an action
    /// to open given records. If there's more than one record, it will be a
    /// List, otherwise it's a Form. Given keyword arguments will overwrite
    /// default ones.
    pub async fn _get_records_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let (extra_args, extra_kwargs) = p.remaining();
        if !extra_args.is_empty() {
            return Err(OdooError::internal("_get_records_action() takes no positional arguments"));
        }

        // `self.ids` silently filters out new records (`NewId`s)
        let ids: Vec<i64> = recs.ids().iter().filter_map(Id::as_i64).collect();

        let mut action = Object::new();
        action.insert("type".to_string(), v!("ir.actions.act_window"));
        action.insert("res_model".to_string(), Value::from(recs.model_name()));
        action.insert("target".to_string(), v!("current"));
        action.insert("context".to_string(), Value::Object(recs.env().context().clone()));
        match ids.len() {
            0 => {
                action.insert("views".to_string(), v!([v!([false, "form"])]));
            }
            1 => {
                action.insert("views".to_string(), v!([v!([false, "form"])]));
                action.insert("res_id".to_string(), Value::from(ids[0]));
            }
            _ => {
                action.insert("views".to_string(), v!([v!([false, "list"]), v!([false, "form"])]));
                action.insert("domain".to_string(), v!([v!(["id", "in", ids])]));
            }
        }
        for (key, value) in extra_kwargs {
            action.insert(key, value);
        }
        Ok(Ret::Value(Value::Object(action)))
    }
}

method! {
    /// `_onchange_spec(view_info=None)` (ir_ui_view.py:3348): return the
    /// onchange spec from a view description; if not given, the result of
    /// `self.get_view()` is used.
    pub async fn _onchange_spec(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let view_info: Option<Object> = p.opt::<Value>("view_info")?.and_then(|value| value.as_object().cloned());
        p.done()?;
        let view_info = match view_info {
            Some(view_info) => view_info,
            None => {
                let ret = recs.call("get_view", &[], &Object::new()).await?;
                ret_into_value(ret)?
                    .as_object()
                    .cloned()
                    .ok_or_else(|| OdooError::internal("get_view() did not return a dict"))?
            }
        };

        let arch = view_info
            .get("arch")
            .and_then(Value::as_str)
            .ok_or_else(|| OdooError::internal("view info has no arch"))?
            .to_string();

        // for traversing the XML arch and populating result
        let mut result = Object::new();
        {
            let tree = XmlTree::parse_str(&arch)?;
            let root = tree
                .root_element()
                .ok_or_else(|| OdooError::internal("view arch is empty"))?;
            process_onchange_spec(root, "", &mut result)?;
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

/// The `process` closure of `_onchange_spec`.
fn process_onchange_spec(node: XmlNode, prefix: &str, result: &mut Object) -> OdooResult<()> {
    if node.tag().as_deref() == Some("field") {
        let name = node
            .get("name")
            .ok_or_else(|| OdooError::internal("KeyError: 'name'"))?
            .to_string();
        let names = if prefix.is_empty() { name } else { format!("{prefix}.{name}") };
        // Python: `if not result.get(names): result[names] = node.attrib.get('on_change')`
        if result.get(&names).is_none_or(|value| !value.is_truthy()) {
            result.insert(names.clone(), node.get("on_change").map(Value::from).unwrap_or(null));
        }
        // traverse the subviews included in relational fields
        for child_view in xpath_elements(node, "./*[descendant::field]", &[])? {
            process_onchange_spec(child_view, &names, result)?;
        }
    } else {
        for child in node.element_children() {
            process_onchange_spec(child, prefix, result)?;
        }
    }
    Ok(())
}

method! {
    /// `_get_fields_spec(view_info=None)` (ir_ui_view.py:3374): return the
    /// fields specification from a view description; if not given, the result
    /// of `self.get_view()` is used.
    pub async fn _get_fields_spec(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let view_info: Option<Object> = p.opt::<Value>("view_info")?.and_then(|value| value.as_object().cloned());
        p.done()?;
        let view_info = match view_info {
            Some(view_info) => view_info,
            None => {
                let ret = recs.call("get_view", &[], &Object::new()).await?;
                ret_into_value(ret)?
                    .as_object()
                    .cloned()
                    .ok_or_else(|| OdooError::internal("get_view() did not return a dict"))?
            }
        };

        let arch = view_info
            .get("arch")
            .and_then(Value::as_str)
            .ok_or_else(|| OdooError::internal("view info has no arch"))?
            .to_string();

        let mut result = Object::new();
        {
            let tree = XmlTree::parse_str(&arch)?;
            let root = tree
                .root_element()
                .ok_or_else(|| OdooError::internal("view arch is empty"))?;
            fill_fields_spec(root, recs, &mut result)?;
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

/// The `fill_spec` closure of `_get_fields_spec`.
fn fill_fields_spec(node: XmlNode, model: &Records, fields_spec: &mut Object) -> OdooResult<()> {
    if node.tag().as_deref() == Some("field") {
        let field_name = node
            .get("name")
            .ok_or_else(|| OdooError::internal("KeyError: 'name'"))?
            .to_string();
        let field_spec = fields_spec.entry(field_name.clone()).or_insert_with(Value::object);
        if let Some(field) = model.class().field(&field_name) {
            let mut sub_fields_spec = Object::new();
            if field.ty == FieldType::Many2one {
                sub_fields_spec.entry("display_name".to_string()).or_insert_with(Value::object);
            }
            if field.ty.is_relational() {
                let comodel_name = field
                    .args
                    .comodel()
                    .ok_or_else(|| OdooError::internal(format!("field {} has no comodel_name", field.name)))?
                    .to_string();
                let comodel = model.env().model(&comodel_name);
                for child in node.element_children() {
                    fill_fields_spec(child, &comodel, &mut sub_fields_spec)?;
                }
            }
            if field.ty == FieldType::One2many {
                // Python: `sub_fields_spec.pop(field.inverse_name, None)`
                if let FieldArgs::One2many { inverse_name: Some(inverse_name), .. } = &field.args {
                    sub_fields_spec.shift_remove(inverse_name.as_str());
                }
            }
            if !sub_fields_spec.is_empty() {
                // `field_spec.setdefault('fields', {}).update(sub_fields_spec)`
                if let Value::Object(field_spec_obj) = field_spec {
                    let fields_entry = field_spec_obj.entry("fields".to_string()).or_insert_with(Value::object);
                    if let Value::Object(fields_obj) = fields_entry {
                        for (key, value) in sub_fields_spec {
                            fields_obj.insert(key, value);
                        }
                    }
                }
            }
        }
    } else {
        for child in node.element_children() {
            fill_fields_spec(child, model, fields_spec)?;
        }
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    //! Tests of the default view generators and of the pure helpers, ported
    //! from `odoo/addons/test_base/tests/test_orm/test_views.py` (the
    //! `TestDefaultView` cases, which only read the model fields) and from the
    //! Python behaviour of the spec-building methods.

    use std::sync::Arc;

    use odoo_orm::addon::ModelDef;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::method::{MethodCtx, MethodFn, Ret};
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::records::{ContextReplace, Records};
    use odoo_orm::registry::Registry;

    use super::*;
    use super::super::Base;
    use super::super::block_on;

    /// Insert `field` into `class`, running the field setup the registry
    /// composition runs (`setup_attrs`), so the derived attributes (store,
    /// readonly) match a real registry class.
    fn add_field(class: &mut ModelClass, field: FieldDef) {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(&class.name, &name);
        class.fields.insert(name, field);
    }

    /// Register the methods of the `Base` extension on a fixture class, the
    /// way the registry composition puts them on every model.
    fn register_base_methods(class: &mut ModelClass) {
        for method in Base.methods() {
            class
                .methods
                .insert(method.name.to_string(), Arc::new(MethodChain::from_methods(vec![method])));
        }
    }

    /// Call a `method!` function directly, with a one-method chain context.
    pub async fn call_method(recs: &Records, func: MethodFn, args: &[Value], kwargs: &Object) -> OdooResult<Ret> {
        let chain = Arc::new(MethodChain::from_methods(Vec::new()));
        let mut cx = MethodCtx::new(chain, 0);
        func(recs, args, kwargs, &mut cx).await
    }

    fn value_result(ret: OdooResult<Ret>) -> Value {
        match ret.expect("call failed") {
            Ret::Value(value) => value,
            other => panic!("expected a value, got {other:?}"),
        }
    }

    // -- the fields of the test_base fixtures -------------------------------

    /// `test_orm.company` (test_base/models/test_orm.py:674).
    fn company_fields() -> Vec<FieldDef> {
        vec![
            FieldDef::id(),
            FieldDef::char("display_name").readonly(true),
            FieldDef::char("foo"),
            FieldDef::text("text"),
            FieldDef::date("date"),
            FieldDef::datetime("moment"),
            FieldDef::many2one("tag_id", "test_orm.multi.tag"),
            FieldDef::boolean("truth"),
            FieldDef::integer("count"),
            FieldDef::float("phi"),
            FieldDef::html("html1"),
            FieldDef::html("html2"),
            FieldDef::many2one("company_id", "res.company"),
            FieldDef::many2one("partner_id", "res.partner"),
        ]
    }

    #[test]
    fn test_default_form_view() {
        block_on(async {
        // expected value from test_base/tests/test_orm/test_views.py
        let mut registry = Registry::init("test_db_default_form", Vec::new());
        let class = {
            let mut class =
                ModelClass::new("test_orm.company", ModelMeta::new("test_orm.company").description("Test ORM Company"));
            for field in company_fields() {
                add_field(&mut class, field);
            }
            Arc::new(class)
        };
        registry.set_model("test_orm.company", Arc::clone(&class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let recs = Records::new(env, class, ());
        assert_eq!(
            value_result(call_method(&recs, _get_default_form_view, &[], &Object::new()).await),
            v!("<form><sheet string=\"Test ORM Company\"><group><group><field name=\"foo\"/></group></group><group><field name=\"text\"/></group><group><group><field name=\"date\"/><field name=\"tag_id\"/><field name=\"count\"/></group><group><field name=\"moment\"/><field name=\"truth\"/><field name=\"phi\"/></group></group><group><field name=\"html1\"/></group><group><field name=\"html2\"/></group><group><group><field name=\"company_id\"/></group><group><field name=\"partner_id\"/></group></group><group><separator/></group></sheet></form>"),
        );
        });
    }

    #[test]
    fn test_default_view_with_binaries() {
        block_on(async {
        // expected value from test_base/tests/test_orm/test_views.py;
        // `binary.test` has `img = fields.Image()` and `bin1 = fields.Binary()`
        let mut registry = Registry::init("test_db_default_binary", Vec::new());
        let class = {
            let mut class = ModelClass::new("binary.test", ModelMeta::new("binary.test").description("binary.test"));
            add_field(&mut class, FieldDef::id());
            add_field(&mut class, FieldDef::image("img"));
            add_field(&mut class, FieldDef::binary("bin1"));
            Arc::new(class)
        };
        registry.set_model("binary.test", Arc::clone(&class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let recs = Records::new(env, class, ());
        assert_eq!(
            value_result(call_method(&recs, _get_default_form_view, &[], &Object::new()).await),
            v!("<form><sheet string=\"binary.test\"><group><group><field name=\"img\"/></group><group><field name=\"bin1\"/></group></group><group><separator/></group></sheet></form>"),
        );
        });
    }

    #[test]
    fn test_default_calendar_view() {
        block_on(async {
        // expected value from test_base/tests/test_orm/test_views.py;
        // `calendar.test` has computed date_start/date_end (not searchable)
        // and stored x_date_start/x_date_end.
        let mut registry = Registry::init("test_db_default_calendar", Vec::new());
        let class = {
            let mut class = ModelClass::new("calendar.test", ModelMeta::new("calendar.test").description("calendar.test"));
            add_field(&mut class, FieldDef::id());
            add_field(&mut class, FieldDef::date("date_start").compute("_compute_date"));
            add_field(&mut class, FieldDef::date("date_end").compute("_compute_date"));
            add_field(&mut class, FieldDef::date("x_date_start"));
            add_field(&mut class, FieldDef::date("x_date_end"));
            Arc::new(class)
        };
        registry.set_model("calendar.test", Arc::clone(&class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let recs = Records::new(env, class, ());
        assert_eq!(
            value_result(call_method(&recs, _get_default_calendar_view, &[], &Object::new()).await),
            v!("<calendar string=\"calendar.test\" date_start=\"x_date_start\" date_stop=\"x_date_end\"><field name=\"id\"/></calendar>"),
        );
        });
    }

    #[test]
    fn test_default_calendar_view_needs_a_date() {
        block_on(async {
        let mut registry = Registry::init("test_db_default_calendar2", Vec::new());
        let class = {
            let mut class = ModelClass::new("x", ModelMeta::new("x"));
            add_field(&mut class, FieldDef::char("name"));
            Arc::new(class)
        };
        registry.set_model("x", Arc::clone(&class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let recs = Records::new(env, class, ());
        let err = call_method(&recs, _get_default_calendar_view, &[], &Object::new()).await.unwrap_err();
        assert!(err.is_user_error(), "{err}");
        });
    }

    #[test]
    fn test_default_simple_views() {
        block_on(async {
        let mut registry = Registry::init("test_db_default_simple", Vec::new());
        let class = {
            let mut class = ModelClass::new("x", ModelMeta::new("x").description("X Model"));
            add_field(&mut class, FieldDef::char("name"));
            Arc::new(class)
        };
        registry.set_model("x", Arc::clone(&class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let recs = Records::new(env, class, ());
        // search/list/graph views are built on the rec_name fallback (name)
        assert_eq!(
            value_result(call_method(&recs, _get_default_search_view, &[], &Object::new()).await),
            v!("<search string=\"X Model\"><field name=\"name\"/></search>"),
        );
        assert_eq!(
            value_result(call_method(&recs, _get_default_list_view, &[], &Object::new()).await),
            v!("<list string=\"X Model\"><field name=\"name\"/></list>"),
        );
        assert_eq!(
            value_result(call_method(&recs, _get_default_graph_view, &[], &Object::new()).await),
            v!("<graph string=\"X Model\"><field name=\"name\"/></graph>"),
        );
        // pivot has no field; kanban wraps the field in a card template
        assert_eq!(
            value_result(call_method(&recs, _get_default_pivot_view, &[], &Object::new()).await),
            v!("<pivot string=\"X Model\"/>"),
        );
        assert_eq!(
            value_result(call_method(&recs, _get_default_kanban_view, &[], &Object::new()).await),
            v!("<kanban string=\"X Model\"><templates><t t-name=\"card\"><field name=\"name\"/></t></templates></kanban>"),
        );
        // without a name field, the rec_name fallback is 'id'
        let mut registry = Registry::init("test_db_default_simple2", Vec::new());
        let class = {
            let mut class = ModelClass::new("y", ModelMeta::new("y").description("Y"));
            add_field(&mut class, FieldDef::id());
            Arc::new(class)
        };
        registry.set_model("y", Arc::clone(&class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let recs = Records::new(env, class, ());
        assert_eq!(
            value_result(call_method(&recs, _get_default_search_view, &[], &Object::new()).await),
            v!("<search string=\"Y\"><field name=\"id\"/></search>"),
        );
        });
    }

    // -- the hook methods ---------------------------------------------------

    #[test]
    fn test_hooks_and_defaults() {
        block_on(async {
        let mut registry = Registry::init("test_db_hooks", Vec::new());
        let mut class = ModelClass::new("res.thing", ModelMeta::new("res.thing").description("Thing"));
        add_field(&mut class, FieldDef::char("name"));
        register_base_methods(&mut class);
        let class = Arc::new(class);
        registry.set_model("res.thing", Arc::clone(&class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let recs = Records::new(env, class, vec![Id::Db(42)]);

        // get_empty_list_help returns its argument
        let ret = call_method(&recs, get_empty_list_help, &[v!("Create one!")], &Object::new()).await.unwrap();
        assert_eq!(value_result(Ok(ret)), v!("Create one!"));

        // view_header_get returns False
        let ret = call_method(&recs, view_header_get, &[v!(1), v!("form")], &Object::new()).await.unwrap();
        assert_eq!(value_result(Ok(ret)), v!(false));

        // get_formview_id returns False
        let ret = call_method(&recs, get_formview_id, &[], &vals! {"access_uid": null}).await.unwrap();
        assert_eq!(value_result(Ok(ret)), v!(false));
        });
    }

    #[test]
    fn test_get_record_default_action() {
        block_on(async {
        let mut registry = Registry::init("test_db_default_action", Vec::new());
        let mut class = ModelClass::new("res.thing", ModelMeta::new("res.thing").description("Thing"));
        add_field(&mut class, FieldDef::char("name"));
        register_base_methods(&mut class);
        let class = Arc::new(class);
        registry.set_model("res.thing", Arc::clone(&class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let recs = Records::new(env.clone(), class, vec![Id::Db(42)])
            .with_context(vals! {"active_test": false});

        let ret = recs.call("get_record_default_action", &[], &Object::new()).await.unwrap();
        let Ret::Value(action) = ret else { panic!("expected a value") };
        assert_eq!(action.get("type").and_then(Value::as_str), Some("ir.actions.act_window"));
        assert_eq!(action.get("res_model").and_then(Value::as_str), Some("res.thing"));
        assert_eq!(action.get("target").and_then(Value::as_str), Some("current"));
        assert_eq!(action.get("res_id").and_then(Value::as_i64), Some(42));
        // views: [(False, 'form')] -- get_formview_id returns False
        let views = action.get("views").and_then(Value::as_slice).unwrap();
        let expected = v!([v!([false, "form"])]);
        assert_eq!(views, expected.as_slice().unwrap());
        // context: a copy of the environment context
        let context = action.get("context").and_then(Value::as_object).unwrap();
        assert!(context.contains_key("active_test"));
        let _ = env;
        });
    }

    #[test]
    fn test_get_records_action() {
        block_on(async {
        let mut registry = Registry::init("test_db_records_action", Vec::new());
        let mut class = ModelClass::new("res.thing", ModelMeta::new("res.thing"));
        add_field(&mut class, FieldDef::char("name"));
        register_base_methods(&mut class);
        let class = Arc::new(class);
        registry.set_model("res.thing", Arc::clone(&class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));

        // no record: a form view without res_id
        let recs = Records::new(env.clone(), Arc::clone(&class), ());
        let ret = recs.call("_get_records_action", &[], &Object::new()).await.unwrap();
        let Ret::Value(action) = ret else { panic!("expected a value") };
        let expected = v!([v!([false, "form"])]);
        assert_eq!(action.get("views").and_then(Value::as_slice), expected.as_slice());
        assert!(action.get("res_id").is_none());
        assert!(action.get("domain").is_none());

        // one record: a form view with res_id
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(7)]);
        let ret = recs.call("_get_records_action", &[], &Object::new()).await.unwrap();
        let Ret::Value(action) = ret else { panic!("expected a value") };
        assert_eq!(action.get("res_id").and_then(Value::as_i64), Some(7));
        assert!(action.get("domain").is_none());

        // several records: list then form, restricted by a domain
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(7), Id::Db(9)]);
        let ret = recs.call("_get_records_action", &[], &Object::new()).await.unwrap();
        let Ret::Value(action) = ret else { panic!("expected a value") };
        let expected_views = v!([v!([false, "list"]), v!([false, "form"])]);
        assert_eq!(action.get("views").and_then(Value::as_slice), expected_views.as_slice());
        let expected_domain = v!([v!(["id", "in", v!([7, 9])])]);
        assert_eq!(action.get("domain").and_then(Value::as_slice), expected_domain.as_slice());

        // keyword arguments overwrite the default keys
        let ret = recs
            .call("_get_records_action", &[], &vals! {"target": "new", "name": "Things"})
            .await
            .unwrap();
        let Ret::Value(action) = ret else { panic!("expected a value") };
        assert_eq!(action.get("target").and_then(Value::as_str), Some("new"));
        assert_eq!(action.get("name").and_then(Value::as_str), Some("Things"));
        });
    }

    // -- _get_view_cache_key / _get_view_field_attributes --------------------

    #[test]
    fn test_get_view_cache_key() {
        block_on(async {
        let mut registry = Registry::init("test_db_cache_key", Vec::new());
        let mut class = ModelClass::new("res.thing", ModelMeta::new("res.thing"));
        add_field(&mut class, FieldDef::char("name"));
        register_base_methods(&mut class);
        let class = Arc::new(class);
        registry.set_model("res.thing", Arc::clone(&class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let recs = Records::new(env, Arc::clone(&class), ()).with_context(ContextReplace(vals! {
            "lang": "en_US",
            "form_view_ref": "base.some_view",
            "unrelated": v!(1),
        }));

        let ret = call_method(&recs, _get_view_cache_key, &[], &vals! {"mobile": true}).await.unwrap();
        let Ret::Value(key) = ret else { panic!("expected a value") };
        let items = key.as_slice().unwrap();
        assert_eq!(items.len(), 6);
        assert!(items[0].is_null(), "no view id");
        assert_eq!(items[1].as_str(), Some("form"));
        assert_eq!(items[2].as_bool(), Some(true), "options.get('mobile')");
        assert_eq!(items[3].as_str(), Some("en_US"), "env.lang");
        // the *_view_ref context keys are appended, the others are not
        assert_eq!(items[4].as_str(), Some("form_view_ref"));
        assert_eq!(items[5].as_str(), Some("base.some_view"));

        // a view id and no options
        let ret = call_method(&recs, _get_view_cache_key, &[v!(3)], &Object::new()).await.unwrap();
        let Ret::Value(key) = ret else { panic!("expected a value") };
        let items = key.as_slice().unwrap();
        assert_eq!(items[0].as_i64(), Some(3));
        assert_eq!(items.len(), 6);
        assert!(items[2].is_null(), "no mobile option");
        });
    }

    #[test]
    fn test_get_view_field_attributes() {
        block_on(async {
        let mut registry = Registry::init("test_db_field_attrs", Vec::new());
        let mut class = ModelClass::new("res.thing", ModelMeta::new("res.thing"));
        add_field(&mut class, FieldDef::char("name"));
        register_base_methods(&mut class);
        let class = Arc::new(class);
        registry.set_model("res.thing", Arc::clone(&class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let recs = Records::new(env, class, ());

        let ret = recs.call("_get_view_field_attributes", &[], &Object::new()).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        let names: Vec<&str> = value.as_slice().unwrap().iter().filter_map(Value::as_str).collect();
        assert!(names.contains(&"string") && names.contains(&"type") && names.contains(&"readonly"));
        assert_eq!(names.len(), VIEW_FIELD_ATTRIBUTES.len());
        });
    }

    // -- _get_view_fields ----------------------------------------------------

    #[test]
    fn test_get_view_fields() {
        block_on(async {
        let mut registry = Registry::init("test_db_view_fields", Vec::new());
        let mut class = ModelClass::new("res.thing", ModelMeta::new("res.thing"));
        add_field(&mut class, FieldDef::id());
        add_field(&mut class, FieldDef::char("name"));
        add_field(&mut class, FieldDef::datetime("write_date"));
        add_field(&mut class, FieldDef::float("amount"));
        add_field(&mut class, FieldDef::char("state"));
        register_base_methods(&mut class);
        let class = Arc::new(class);
        registry.set_model("res.thing", Arc::clone(&class));
        // the comodel of the models dict (Python: self.env[model])
        let mut other = ModelClass::new("other.model", ModelMeta::new("other.model"));
        add_field(&mut other, FieldDef::datetime("write_date"));
        registry.set_model("other.model", Arc::new(other));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let recs = Records::new(env, Arc::clone(&class), ());

        // kanban/list/form: add id and write_date on every model of the dict
        let ret = recs
            .call("_get_view_fields", &[v!("kanban"), v!({"other.model": v!(["name"])})], &Object::new())
            .await
            .unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        let names: Vec<&str> = value
            .get("other.model")
            .and_then(Value::as_slice)
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(names.contains(&"name") && names.contains(&"id") && names.contains(&"write_date"));

        // search: the whole field list of the model replaces the entry
        let ret = recs
            .call("_get_view_fields", &[v!("search"), v!({"res.thing": v!(["name"])})], &Object::new())
            .await
            .unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        let names: Vec<&str> = value
            .get("res.thing")
            .and_then(Value::as_slice)
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(names, vec!["id", "name", "write_date", "amount", "state"]);

        // graph/pivot: Python calls set.union without assigning it back (a
        // no-op); a missing entry raises KeyError
        let ret = recs
            .call("_get_view_fields", &[v!("graph"), v!({"res.thing": v!(["name"])})], &Object::new())
            .await
            .unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        let names: Vec<&str> = value
            .get("res.thing")
            .and_then(Value::as_slice)
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(names, vec!["name"], "the union result is discarded, like Python");

        let err = recs
            .call("_get_view_fields", &[v!("pivot"), v!({"other.model": v!(["name"])})], &Object::new())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("KeyError"), "{err}");
        });
    }

    // -- _onchange_spec / _get_fields_spec ------------------------------------

    fn spec_fixture() -> Records {
        let mut registry = Registry::init("test_db_spec", Vec::new());
        let mut class = ModelClass::new("res.thing", ModelMeta::new("res.thing"));
        add_field(&mut class, FieldDef::char("a"));
        add_field(&mut class, FieldDef::many2one("partner_id", "some.model"));
        add_field(&mut class, FieldDef::one2many("message_ids", "some.model", "partner_id"));
        let mut comodel = ModelClass::new("some.model", ModelMeta::new("some.model"));
        add_field(&mut comodel, FieldDef::char("child"));
        add_field(&mut comodel, FieldDef::char("other"));
        add_field(&mut comodel, FieldDef::many2one("partner_id", "res.thing"));
        register_base_methods(&mut class);
        registry.set_model("res.thing", Arc::new(class));
        registry.set_model("some.model", Arc::new(comodel));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        Records::new(env.clone(), env.registry().get_model("res.thing").unwrap(), ())
    }

    #[test]
    fn test_onchange_spec() {
        block_on(async {
        let recs = spec_fixture();
        let view_info = vals!({
            "arch": "<form><field name='a' on_change='1'/><field name='partner_id'><list><field name='child' on_change='2'/></list></field><div><field name='b'/></div></form>",
        });
        let ret = recs.call("_onchange_spec", &[], &vals! {"view_info": view_info}).await.unwrap();
        let Ret::Value(spec) = ret else { panic!("expected a value") };
        assert_eq!(spec.get("a").and_then(Value::as_str), Some("1"));
        // partner_id itself and the subview field are registered with their
        // dotted name; fields without on_change map to None
        assert!(spec.get("partner_id").unwrap().is_null());
        assert_eq!(spec.get("partner_id.child").and_then(Value::as_str), Some("2"));
        assert!(spec.get("b").unwrap().is_null());
        });
    }

    #[test]
    fn test_get_fields_spec() {
        block_on(async {
        let recs = spec_fixture();
        let view_info = vals!({
            "arch": "<form><field name='a'/><field name='partner_id'><field name='child'/><field name='other'/></field><field name='message_ids'><field name='a'/><field name='partner_id'/></field></form>",
        });
        let ret = recs.call("_get_fields_spec", &[], &vals! {"view_info": view_info}).await.unwrap();
        let Ret::Value(spec) = ret else { panic!("expected a value") };
        // a plain char field: an empty spec
        assert_eq!(spec.get("a").and_then(Value::as_object), Some(&Object::new()));
        // a many2one: display_name plus the subview fields
        let partner_fields = spec
            .get("partner_id")
            .and_then(|value| value.get("fields"))
            .and_then(Value::as_object)
            .unwrap();
        assert!(partner_fields.contains_key("display_name"));
        assert!(partner_fields.contains_key("child"));
        assert!(partner_fields.contains_key("other"));
        // a one2many: the inverse field is popped from the sub spec
        let message_fields = spec
            .get("message_ids")
            .and_then(|value| value.get("fields"))
            .and_then(Value::as_object)
            .unwrap();
        assert!(message_fields.contains_key("a"));
        assert!(!message_fields.contains_key("partner_id"), "the inverse_name is popped");
        });
    }

    #[test]
    fn test_view_field_attributes_table() {
        // the attribute list, as in ir_ui_view.py:3289
        assert_eq!(VIEW_FIELD_ATTRIBUTES.first(), Some(&"change_default"));
        assert_eq!(VIEW_FIELD_ATTRIBUTES.last(), Some(&"group_expand"));
    }
}
