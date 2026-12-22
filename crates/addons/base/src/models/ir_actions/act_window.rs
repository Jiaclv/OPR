//! Port of `odoo/addons/base/models/ir_actions.py` lines 243-377 (unit
//! base-ir-actions): `IrActionsAct_Window`, the window action.

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::records::ContextReplace;

use super::{
    compute_views_list, in_ids_domain, static_selection, union_readable_fields, view_mode_check_error,
    ACT_WINDOW_READABLE_FIELDS,
};

/// `ir.actions.act_window`: opens a view window on a model.
pub struct IrActionsActWindow;

impl ModelDef for IrActionsActWindow {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        // `_name = 'ir.actions.act_window'` with
        // `_inherit = ['ir.actions.actions']`.
        ModelMeta {
            inherit: vec!["ir.actions.actions".to_string()],
            ..ModelMeta::new("ir.actions.act_window")
                .description("Action Window")
                .table("ir_act_window")
                .order("name, id")
                .allow_sudo_commands(false)
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("type").default(v!("ir.actions.act_window")),
            FieldDef::many2one("view_id", "ir.ui.view").string("View Ref.").ondelete("set null"),
            FieldDef::char("domain")
                .string("Domain Value")
                .help("Optional domain filtering of the destination data, as a Python expression"),
            FieldDef::char("context")
                .string("Context Value")
                .default(v!({}))
                .required(true)
                .help("Context dictionary as Python expression, empty by default (Default: {})"),
            FieldDef::integer("res_id").string("Record ID").help(
                "Database ID of record to open in form view, when ``view_mode`` is set to 'form' only",
            ),
            FieldDef::char("res_model")
                .string("Destination Model")
                .required(true)
                .help("Model name of the object to open in the view window"),
            FieldDef::selection(
                "target",
                static_selection(&[
                    ("current", "Current Window"),
                    ("new", "New Window"),
                    ("fullscreen", "Full Screen"),
                    ("main", "Main action of Current Window"),
                ]),
            )
            .default(v!("current"))
            .string("Target Window"),
            FieldDef::char("view_mode")
                .required(true)
                .default(v!("list,form"))
                .help("Comma-separated list of allowed view modes, such as 'form', 'list', 'calendar', etc. (Default: list,form)"),
            FieldDef::char("mobile_view_mode").default(v!("kanban")).help(
                "First view mode in mobile and small screen environments (default='kanban'). If it can't be found among available view modes, the same mode as for wider screens is used)",
            ),
            FieldDef::char("usage")
                .string("Action Usage")
                .help("Used to filter menu and home actions from the user form."),
            FieldDef::one2many("view_ids", "ir.actions.act_window.view", "act_window_id").string("No of Views"),
            FieldDef::json("views").compute("_compute_views").help(
                "This function field computes the ordered list of views that should be enabled \
                 when displaying the result of an action, federating view mode, views and \
                 reference view. The result is returned as an ordered list of pairs (view_id,view_mode).",
            ),
            FieldDef::integer("limit").default(v!(80)).help("Default limit for the list view"),
            FieldDef::many2many("group_ids", "res.groups", "ir_act_window_group_rel", "act_id", "gid").string("Groups"),
            FieldDef::many2one("search_view_id", "ir.ui.view").string("Search View Ref."),
            FieldDef::one2many("embedded_action_ids", "ir.embedded.actions", "")
                .compute("_compute_embedded_actions"),
            FieldDef::boolean("filter"),
            FieldDef::boolean("cache")
                .string("Data Caching")
                .default(v!(true))
                .help("If enabled, this action will cache the related data used in list, Kanban and form views with the aim to increase the loading speed"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_check_model", act_window_check_model).constrains(&["res_model", "binding_model_id"]),
            Method::new("_compute_views", act_window_compute_views)
                .depends(&["view_ids.view_mode", "view_mode", "view_id.type"]),
            Method::new("_check_view_mode", act_window_check_view_mode).constrains(&["view_mode"]),
            Method::new("_compute_embedded_actions", act_window_compute_embedded_actions),
            Method::new("read", act_window_read),
            Method::new("create", act_window_create).create_multi(),
            Method::new("exists", act_window_exists),
            Method::new("_existing", act_window_existing).model().ormcache("default", &[]),
            Method::new("_get_readable_fields", act_window_get_readable_fields),
            Method::new("_get_action_dict", act_window_get_action_dict),
        ]
    }
}

method! {
    /// `_check_model()` -- `@api.constrains('res_model', 'binding_model_id')`
    /// (ir_actions.py:252).
    async fn act_window_check_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for action in recs.iter() {
            let res_model = action.get("res_model").await?;
            if !recs.env().contains_model(&res_model.to_string()) {
                return Err(OdooError::validation(format!(
                    "Invalid model name \"{}\" in action definition.",
                    res_model
                )));
            }
            let binding_model_id = action.recs("binding_model_id").await?;
            if !binding_model_id.is_empty() {
                let binding_model = binding_model_id.get("model").await?.to_string();
                if !recs.env().contains_model(&binding_model) {
                    return Err(OdooError::validation(format!(
                        "Invalid model name \"{}\" in action definition.",
                        binding_model
                    )));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_views()` --
    /// `@api.depends('view_ids.view_mode', 'view_mode', 'view_id.type')`:
    /// compute an ordered list of the specific view modes that should be
    /// enabled when displaying the result of this action, along with the
    /// ID of the specific view to use for each mode, if any were required.
    ///
    /// This function hides the logic of determining the precedence between
    /// the view_modes string, the view_ids o2m, and the view_id m2o that
    /// can be set on the action. (ir_actions.py:260)
    async fn act_window_compute_views(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for act in recs.iter() {
            let mut view_rows: Vec<(Value, Value)> = Vec::new();
            for view in act.recs("view_ids").await?.iter() {
                let view_id = view.get("view_id").await?;
                let view_mode = view.get("view_mode").await?;
                view_rows.push((view_id, view_mode));
            }
            let view_mode = act.get("view_mode").await?.to_string();
            let view_id = act.recs("view_id").await?;
            // Python reads `act.view_id.type` and `act.view_id.id`, which are
            // the falsy values on an empty many2one; the port carries them as
            // `None` and the helper behaves the same.
            let view_id = if view_id.is_empty() {
                None
            } else {
                let id = view_id.id()?.to_value();
                let view_type = view_id.get("type").await?;
                Some((id, view_type))
            };
            act.set("views", compute_views_list(&view_rows, &view_mode, view_id.as_ref()))
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_view_mode()` -- `@api.constrains('view_mode')`
    /// (ir_actions.py:283).
    async fn act_window_check_view_mode(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for rec in recs.iter() {
            let view_mode = rec.get("view_mode").await?.to_string();
            if let Some(message) = view_mode_check_error(&view_mode) {
                return Err(OdooError::validation(message));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_embedded_actions()` (ir_actions.py:320).
    async fn act_window_compute_embedded_actions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let domain = in_ids_domain("parent_action_id", recs);
        let embedded_actions = recs
            .model("ir.embedded.actions")
            .search(&domain, 0, None, None)
            .await?
            .filtered_field("is_visible")
            .await?;
        for action in recs.iter() {
            let mine = embedded_actions
                .filtered(|rec| {
                    let action = action.clone();
                    Box::pin(async move {
                        let parent = rec.recs("parent_action_id").await?;
                        Ok(parent == action)
                    })
                })
                .await?;
            let ids: Vec<Value> = mine.ids().iter().map(Id::to_value).collect();
            action.set("embedded_action_ids", Value::Array(ids)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `read(fields=None, load='_classic_read')`: call the method
    /// get_empty_list_help of the model and set the window action help message
    /// (ir_actions.py:325).
    async fn act_window_read(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Option<Vec<String>> = p.opt("fields")?;
        p.done()?;
        let Ret::Value(Value::Array(mut rows)) = cx.call_super(recs, args, kwargs).await? else {
            return Err(OdooError::internal("super().read() did not return a list of dicts"));
        };
        // if not fields or 'help' in fields
        let read_help = match &fields {
            None => true,
            Some(names) => names.iter().any(|name| name == "help"),
        };
        if read_help {
            for values in rows.iter_mut() {
                let Value::Object(values) = values else {
                    return Err(OdooError::internal("read() rows must be dicts"));
                };
                let Some(model) = values.get("res_model").and_then(Value::as_str).map(str::to_string) else {
                    continue;
                };
                if !recs.env().contains_model(&model) {
                    continue;
                }
                let mut eval_ctx = recs.env().context().clone();
                // safe_eval(values.get('context', '{}'), eval_ctx)
                let context_expr = values
                    .get("context")
                    .map(|context| context.to_string())
                    .unwrap_or_else(|| "{}".to_string());
                let context = match odoo_tools::safe_eval::safe_eval(&context_expr, Some(&mut eval_ctx), "eval", None)
                {
                    Ok(Value::Object(context)) => context,
                    Ok(value @ (Value::Bool(_) | Value::Null)) if !value.is_truthy() => Object::new(),
                    Ok(other) => {
                        return Err(OdooError::internal(format!(
                            "action context must evaluate to a dict, got {}",
                            other.py_repr()
                        )));
                    }
                    // except Exception: ctx = {}
                    Err(_error) => Object::new(),
                };
                let help = match values.get("help") {
                    // values.get('help') or ''
                    Some(help) if help.is_truthy() => help.to_string(),
                    _ => String::new(),
                };
                let model_recs = recs.with_context(ContextReplace(context)).env().model(&model);
                let Ret::Value(new_help) = model_recs
                    .call("get_empty_list_help", &[Value::from(help)], &Object::new())
                    .await?
                else {
                    return Err(OdooError::internal("get_empty_list_help() did not return a value"));
                };
                values.insert("help".to_string(), new_help);
            }
        }
        Ok(Ret::Value(Value::Array(rows)))
    }
}

method! {
    /// `create(vals_list)` -- `@api.model_create_multi` (ir_actions.py:342).
    async fn act_window_create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        // a single dict of values is accepted for backward compatibility, as
        // in `create()` (models.py)
        let mut vals_list: Vec<Object> = match &vals_list_value {
            Value::Object(_) => vec![Object::from_value(&vals_list_value)?],
            _ => {
                let items = Vec::<Value>::from_value(&vals_list_value)?;
                let mut vals_list = Vec::with_capacity(items.len());
                for item in &items {
                    vals_list.push(Object::from_value(item)?);
                }
                vals_list
            }
        };
        for vals in vals_list.iter_mut() {
            if !vals.get("name").map(Value::is_truthy).unwrap_or(false)
                && vals.get("res_model").map(Value::is_truthy).unwrap_or(false)
            {
                let Some(res_model) = vals.get("res_model").and_then(Value::as_str) else {
                    return Err(OdooError::internal("res_model must be a string"));
                };
                let model = recs.env().try_model(res_model)?;
                vals.insert("name".to_string(), Value::from(model.class().description()));
            }
        }
        let vals_list = Value::Array(vals_list.into_iter().map(Value::Object).collect());
        cx.call_super(recs, &[vals_list], kwargs).await
    }
}

method! {
    /// `exists()`: the actions of `self` that still have a row
    /// (ir_actions.py:348).
    async fn act_window_exists(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let Ret::Value(existing) = recs.call("_existing", &[], &Object::new()).await? else {
            return Err(OdooError::internal("_existing() did not return a value"));
        };
        let existing_ids: std::collections::HashSet<i64> = existing
            .as_slice()
            .map(|ids| ids.iter().filter_map(Value::as_i64).collect())
            .unwrap_or_default();
        let existing = recs
            .filtered(|record| {
                let existing_ids = existing_ids.clone();
                Box::pin(async move {
                    let id = record.id()?;
                    Ok(matches!(id, Id::Db(db_id) if existing_ids.contains(&db_id)))
                })
            })
            .await?;
        Ok(Ret::Records(existing))
    }
}

method! {
    /// `_existing()` -- `@api.model @api.ormcache()` (ir_actions.py:355).
    async fn act_window_existing(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let sql = format!("SELECT id FROM {}", recs.class().table());
        let cr = recs.env().cr();
        cr.execute(sql, &[]).await?;
        let rows = cr.fetchall().await?;
        Ok(Ret::Value(Value::from_vec(
            rows.iter().filter_map(|row| row.first().and_then(Value::as_i64)),
        )))
    }
}

method! {
    /// `_get_readable_fields()` (ir_actions.py:359).
    async fn act_window_get_readable_fields(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let Ret::Value(base) = cx.call_super(recs, args, kwargs).await? else {
            return Err(OdooError::internal("_get_readable_fields() did not return a value"));
        };
        Ok(Ret::Value(union_readable_fields(base, ACT_WINDOW_READABLE_FIELDS)))
    }
}

method! {
    /// `_get_action_dict()`: override to return action content with detailed
    /// embedded actions data if available.
    ///
    /// :return: A dict with updated action dictionary including embedded actions information.
    /// (ir_actions.py:367)
    async fn act_window_get_action_dict(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let Ret::Value(mut result) = cx.call_super(recs, args, kwargs).await? else {
            return Err(OdooError::internal("super()._get_action_dict() did not return a dict"));
        };
        let Value::Object(result_map) = &mut result else {
            return Err(OdooError::internal("super()._get_action_dict() did not return a dict"));
        };
        let embedded_action_ids = result_map.get("embedded_action_ids").cloned().unwrap_or(Value::Null);
        if embedded_action_ids.is_truthy() {
            let embedded_actions = recs.model("ir.embedded.actions");
            let Ret::Value(embedded_fields) = embedded_actions
                .call("_get_readable_fields", &[], &Object::new())
                .await?
            else {
                return Err(OdooError::internal("_get_readable_fields() did not return a value"));
            };
            let embedded_fields: Vec<String> = embedded_fields
                .as_slice()
                .map(|fields| {
                    fields
                        .iter()
                        .filter_map(|field| field.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let embedded_field_refs: Vec<&str> = embedded_fields.iter().map(String::as_str).collect();
            let ids = Vec::<i64>::from_value(&embedded_action_ids)?;
            let rows = embedded_actions
                .browse(ids)
                .read(Some(&embedded_field_refs), "_classic_read")
                .await?;
            result_map.insert(
                "embedded_action_ids".to_string(),
                Value::Array(rows.into_iter().map(Value::Object).collect()),
            );
        }
        Ok(Ret::Value(result))
    }
}
