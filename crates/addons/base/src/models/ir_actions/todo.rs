//! Port of `odoo/addons/base/models/ir_actions.py` lines 1401-1515 (unit
//! base-ir-actions): `IrActionsTodo`, the configuration wizards, and
//! `IrActionsClient`, the client actions.

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{static_selection, union_readable_fields, CLIENT_READABLE_FIELDS};

// ---------------------------------------------------------------------------
// IrActionsTodo (ir_actions.py:1401): Configuration Wizards.
// ---------------------------------------------------------------------------

/// `ir.actions.todo`: the configuration wizard to run once.
pub struct IrActionsTodo;

impl ModelDef for IrActionsTodo {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.actions.todo")
            .description("Configuration Wizard")
            .rec_name("action_id")
            .order("sequence, id")
            .allow_sudo_commands(false)
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("action_id", "ir.actions.actions").string("Action").required(true).index(true),
            FieldDef::integer("sequence").default(v!(10)),
            FieldDef::selection("state", static_selection(&[("open", "To Do"), ("done", "Done")]))
                .string("Status")
                .default(v!("open"))
                .required(true),
            FieldDef::char("name"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("create", todo_create).create_multi(),
            Method::new("write", todo_write),
            Method::new("ensure_one_open_todo", todo_ensure_one_open_todo).model(),
            Method::new("unlink", todo_unlink),
            Method::new("action_launch", todo_action_launch),
            Method::new("action_open", todo_action_open),
        ]
    }
}

method! {
    /// `create(vals_list)` -- `@api.model_create_multi` (ir_actions.py:1417).
    async fn todo_create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let todos_ret = cx.call_super(recs, args, kwargs).await?;
        let Ret::Records(todos) = &todos_ret else {
            return Err(OdooError::internal("super().create() did not return a recordset"));
        };
        for todo in todos.iter() {
            if todo.get("state").await?.as_str() == Some("open") {
                recs.call("ensure_one_open_todo", &[], &Object::new()).await?;
            }
        }
        Ok(todos_ret)
    }
}

method! {
    /// `write(vals)` (ir_actions.py:1424).
    async fn todo_write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_value: Value = p.get("vals", Value::Null)?;
        p.done()?;
        let vals = match &vals_value {
            Value::Null => Object::new(),
            value => Object::from_value(value)?,
        };
        let res = cx.call_super(recs, args, kwargs).await?;
        // if vals.get('state', '') == 'open'
        if vals.get("state").and_then(Value::as_str) == Some("open") {
            recs.call("ensure_one_open_todo", &[], &Object::new()).await?;
        }
        Ok(res)
    }
}

method! {
    /// `ensure_one_open_todo()` -- `@api.model`: only one wizard may be in the
    /// open state; the latest open one wins (ir_actions.py:1431).
    async fn todo_ensure_one_open_todo(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let open_todo = recs
            .search(
                &Value::Array(vec![Value::Array(vec![v!("state"), v!("="), v!("open")])]),
                1,
                None,
                Some("sequence asc, id desc"),
            )
            .await?;
        if !open_todo.is_empty() {
            open_todo.write(vals! {"state": "done"}).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `unlink()` (ir_actions.py:1436).
    async fn todo_unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut todos = recs.clone();
        if !todos.is_empty() {
            match recs.env().ref_("base.open_menu", true).await {
                Ok(Some(todo_open_menu)) => {
                    // don't remove base.open_menu todo but set its original action
                    let menu_id = todo_open_menu.id()?;
                    if recs.ids().iter().any(|id| id == &menu_id) {
                        let original_action = recs
                            .env()
                            .ref_("base.action_client_base_menu", true)
                            .await?
                            .ok_or_else(|| {
                                OdooError::internal(
                                    "No record found for unique ID 'base.action_client_base_menu'. It may have been deleted.",
                                )
                            })?;
                        todo_open_menu.set("action_id", original_action.id()?.to_value()).await?;
                        // self -= todo_open_menu
                        todos = todos.difference(&todo_open_menu)?;
                    }
                }
                // Python catches the ValueError of env.ref()
                Ok(None) => {}
                Err(OdooError::Internal(_)) => {}
                Err(error) => return Err(error),
            }
        }
        // super().unlink() with the reduced `self`
        cx.call_super(&todos, args, kwargs).await
    }
}

method! {
    /// `action_launch()`: launch Action of Wizard (ir_actions.py:1448).
    async fn todo_action_launch(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        recs.lock_for_update(false).await?;
        recs.write(vals! {"state": "done"}).await?;

        // Load action
        let action_id = recs.recs("action_id").await?;
        let action_type = action_id.get("type").await?.to_string();
        let action_db_id = action_id
            .id()?
            .as_i64()
            .ok_or_else(|| OdooError::internal("action_id has no database id"))?;
        let action = recs.env().try_model(&action_type)?.browse(vec![action_db_id]);

        let rows = action.read(None, "_classic_read").await?;
        let mut result = rows
            .into_iter()
            .next()
            .ok_or_else(|| OdooError::internal("read() returned no row"))?;
        if action_type != "ir.actions.act_window" {
            return Ok(Ret::Value(Value::Object(result)));
        }
        // result.setdefault('context', '{}')
        result.entry("context".to_string()).or_insert_with(|| v!("{}"));
        // Open a specific record when res_id is provided in the context:
        //   ctx = safe_eval(result['context'], {'user': self.env.user})
        //   if ctx.get('res_id'): result['res_id'] = ctx.pop('res_id')
        //   ctx['disable_log'] = True
        //   result['context'] = ctx
        // A recordset cannot travel inside a `Value` (contract §13) and the
        // Rust safe_eval has no record reference marker, so the 'user' entry
        // of the evaluation context is not representable yet.
        todo!(
            "TODO(port): ir_actions.py:1464 safe_eval eval context {{'user': self.env.user}} \
             (contract §13; needs a record reference marker in safe_eval, unit tools-c)"
        )
    }
}

method! {
    /// `action_open()`: sets configuration wizard in TODO state
    /// (ir_actions.py:1475).
    async fn todo_action_open(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.write(vals! {"state": "open"}).await?;
        Ok(Ret::Value(Value::Bool(true)))
    }
}

// ---------------------------------------------------------------------------
// IrActionsClient (ir_actions.py:1480).
// ---------------------------------------------------------------------------

/// `ir.actions.client`: an action executed by the web client.
pub struct IrActionsClient;

impl ModelDef for IrActionsClient {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["ir.actions.actions".to_string()],
            ..ModelMeta::new("ir.actions.client")
                .description("Client Action")
                .table("ir_act_client")
                .order("name, id")
                .allow_sudo_commands(false)
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("type").default(v!("ir.actions.client")),
            FieldDef::char("tag")
                .string("Client action tag")
                .required(true)
                .help(
                    "An arbitrary string, interpreted by the client according to its own needs \
                     and wishes. There is no central tag repository across clients.",
                ),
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
            FieldDef::char("res_model")
                .string("Destination Model")
                .help("Optional model, mostly used for needactions."),
            FieldDef::char("context")
                .string("Context Value")
                .default(v!("{}"))
                .required(true)
                .help("Context dictionary as Python expression, empty by default (Default: {})"),
            FieldDef::json("params")
                .compute("_compute_params")
                .inverse("_inverse_params")
                .string("Supplementary arguments")
                .help("Arguments sent to the client along with the view tag"),
            FieldDef::text("params_store").string("Params storage").readonly(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_params", client_compute_params).depends(&["params_store"]),
            Method::new("_inverse_params", client_inverse_params),
            Method::new("_get_readable_fields", client_get_readable_fields),
        ]
    }
}

method! {
    /// `_compute_params()` -- `@api.depends('params_store')` (ir_actions.py:1503).
    async fn client_compute_params(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for record in recs.iter() {
            let params_store = record.get("params_store").await?;
            // record.params = record.params_store and expr_eval(record.params_store, {'uid': self.env.uid})
            let params = if params_store.is_truthy() {
                let mut eval_context = Object::new();
                eval_context.insert("uid".to_string(), Value::Int(recs.env().uid()));
                odoo_tools::safe_eval::expr_eval(params_store.as_str().unwrap_or(""), Some(&eval_context))?
            } else {
                params_store.clone()
            };
            record.set("params", params).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_params()` (ir_actions.py:1507).
    async fn client_inverse_params(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for record in recs.iter() {
            let params = record.get("params").await?;
            // record.params_store = repr(params) if isinstance(params, dict) else params
            let params_store = if params.as_object().is_some() {
                Value::from(params.py_repr())
            } else {
                params
            };
            record.set("params_store", params_store).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_readable_fields()` (ir_actions.py:1512).
    async fn client_get_readable_fields(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let Ret::Value(base) = cx.call_super(recs, args, kwargs).await? else {
            return Err(OdooError::internal("_get_readable_fields() did not return a value"));
        };
        Ok(Ret::Value(union_readable_fields(base, CLIENT_READABLE_FIELDS)))
    }
}
