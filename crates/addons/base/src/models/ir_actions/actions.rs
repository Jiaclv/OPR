//! Port of `odoo/addons/base/models/ir_actions.py` lines 54-240 (unit
//! base-ir-actions): `IrActionsActions`, the base model every action
//! inherits.

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::model_class::SqlConstraint;
use odoo_orm::prelude::*;

use super::{actions_readable_fields_value, in_ids_domain, path_check_error, static_selection};

/// `ir.actions.actions`: the base model every action inherits.
pub struct IrActionsActions;

impl ModelDef for IrActionsActions {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        // `_clear_cache_name = 'default'` has no `ModelMeta` equivalent (see
        // the status file).
        ModelMeta::new("ir.actions.actions")
            .description("Action")
            .table("ir_actions")
            .order("name, id")
            .allow_sudo_commands(false)
            .sql_constraint(SqlConstraint::new(
                "_path_unique",
                "unique(path)",
                "Path to show in the URL must be unique! Please choose another one.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Action Name").required(true).translate(true),
            FieldDef::char("type").string("Action Type").required(true),
            FieldDef::char("xml_id").string("External ID").compute("_compute_xml_id"),
            FieldDef::char("path").string("Path to show in the URL"),
            FieldDef::html("help")
                .string("Action Description")
                .help("Optional help text for the users with a description of the target view, such as its usage and purpose.")
                .translate(true),
            FieldDef::text("explanation")
                .string("Explanation")
                .help("Verbose description of what this action actually does"),
            FieldDef::many2one("binding_model_id", "ir.model")
                .ondelete("cascade")
                .help("Setting a value makes this action available in the sidebar for the given model."),
            FieldDef::selection(
                "binding_type",
                static_selection(&[("action", "Action"), ("report", "Report")]),
            )
            .required(true)
            .default(v!("action")),
            FieldDef::char("binding_view_types").default(v!("list,form")),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_check_path", actions_check_path).constrains(&["path"]),
            Method::new("_compute_xml_id", actions_compute_xml_id),
            Method::new("unlink", actions_unlink),
            Method::new("_unlink_check_home_action", actions_unlink_check_home_action).ondelete(true),
            Method::new("_get_eval_context", actions_get_eval_context).model(),
            Method::new("get_bindings", actions_get_bindings).model(),
            Method::new("_get_bindings", actions_get_bindings_cached)
                .ormcache("default", &["model_name", "self.env.lang"]),
            Method::new("_for_xml_id", actions_for_xml_id).model(),
            Method::new("_get_action_dict", actions_get_action_dict),
            Method::new("_get_readable_fields", actions_get_readable_fields),
        ]
    }
}

method! {
    /// `_check_path()` -- `@api.constrains('path')` (ir_actions.py:83).
    async fn actions_check_path(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for action in recs.iter() {
            let path = action.get("path").await?;
            if !path.is_truthy() {
                continue;
            }
            let path = path.to_string();
            if let Some(message) = path_check_error(&path) {
                return Err(OdooError::validation(message));
            }
            // Tables ir_act_window, ir_act_report_xml, ir_act_url, ir_act_server and ir_act_client
            // inherit from table ir_actions (see base_data.sql). The path must be unique across
            // all these tables. The unique constraint is not enough because a big limitation of
            // the inheritance feature is that unique indexes only apply to single tables, and
            // not accross all the tables. So we need to check the uniqueness of the path manually.
            // For more information, see: https://www.postgresql.org/docs/14/ddl-inherit.html#DDL-INHERIT-CAVEATS

            // Note that, we leave the unique constraint in place to check the uniqueness of the path
            // within the same table before checking the uniqueness across all the tables.
            if recs
                .model("ir.actions.actions")
                .search_count(
                    &Value::Array(vec![Value::Array(vec![v!("path"), v!("="), Value::from(path)])]),
                    None,
                )
                .await?
                > 1
            {
                return Err(OdooError::validation(
                    "Path to show in the URL must be unique! Please choose another one.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_xml_id()` (ir_actions.py:106).
    async fn actions_compute_xml_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // res = self.get_external_id()
        let external_ids = recs.get_external_id().await?;
        for record in recs.iter() {
            let id = record.id()?;
            let xml_id = external_ids
                .iter()
                .find(|(record_id, _)| record_id == &id)
                .map(|(_, xml_id)| Value::from(xml_id.clone()))
                .unwrap_or(Value::Null);
            record.set("xml_id", xml_id).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `unlink()`: unlink ir.action.todo/ir.filters which are related to
    /// actions which will be deleted. NOTE: ondelete cascade will not work on
    /// ir.actions.actions so we will need to do it manually
    /// (ir_actions.py:111).
    async fn actions_unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let domain = in_ids_domain("action_id", recs);
        let todos = recs.model("ir.actions.todo").search(&domain, 0, None, None).await?;
        todos.unlink().await?;
        let filters = recs
            .model("ir.filters")
            .with_context(vals! {"active_test": false})
            .search(&domain, 0, None, None)
            .await?;
        filters.unlink().await?;
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_unlink_check_home_action()` -- `@api.ondelete(at_uninstall=True)`
    /// (ir_actions.py:121).
    async fn actions_unlink_check_home_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let domain = in_ids_domain("action_id", recs);
        let users = recs
            .model("res.users")
            .with_context(vals! {"active_test": false})
            .search(&domain, 0, None, None)
            .await?;
        users.sudo(true).write(vals! {"action_id": null}).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_get_eval_context(action=None)` -- `@api.model`: evaluation context to
    /// pass to safe_eval (ir_actions.py:125).
    async fn actions_get_eval_context(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        // the action is unused by this implementation
        let _action: Option<Value> = p.opt("action")?;
        p.done()?;
        let mut eval_context = Object::new();
        eval_context.insert("uid".to_string(), Value::Int(recs.env().uid()));
        eval_context.insert("time".to_string(), odoo_tools::safe_eval::time_module());
        eval_context.insert("datetime".to_string(), odoo_tools::safe_eval::datetime_module());
        eval_context.insert("dateutil".to_string(), odoo_tools::safe_eval::dateutil_module());
        // Python also puts 'user' (self.env.user), 'timezone' (ZoneInfo),
        // 'float_compare', 'b64encode', 'b64decode', 'BinaryBytes' and
        // 'Command' in the context: the user is a recordset, which cannot
        // travel inside a `Value` (contract §13), and the other entries are
        // callables the safe_eval builtin registry does not expose.
        todo!(
            "TODO(port): ir_actions.py:127 eval-context entries 'user' (recordset-in-Value, \
             contract §13), 'timezone', 'float_compare', 'b64encode/b64decode', 'BinaryBytes', \
             'Command' need a safe_eval builtin-registry extension (unit tools-c)"
        )
    }
}

method! {
    /// `get_bindings(model_name)` -- `@api.model`: retrieve the list of actions
    /// bound to the given model.
    ///
    /// :return: a dict mapping binding types to a list of dict describing
    ///          actions, where the latter is given by calling the method
    ///          ``read`` on the action record. (ir_actions.py:142)
    async fn actions_get_bindings(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        p.done()?;
        let Ret::Value(bindings) = recs
            .call("_get_bindings", &[Value::from(model_name)], &Object::new())
            .await?
        else {
            return Err(OdooError::internal("_get_bindings() did not return a dict"));
        };
        let Value::Object(bindings) = bindings else {
            return Err(OdooError::internal("_get_bindings() did not return a dict"));
        };
        let mut result = Object::new();
        for (action_type, all_actions) in &bindings {
            let mut actions: Vec<Value> = Vec::new();
            for action_value in all_actions.as_slice().unwrap_or(&[]) {
                let Value::Object(mut action) = action_value.clone() else {
                    return Err(OdooError::internal("_get_bindings() rows must be dicts"));
                };
                // groups = action.pop('group_ids', None)
                let groups = action.shift_remove("group_ids");
                if groups.as_ref().map(Value::is_truthy).unwrap_or(false) {
                    // the user may not perform this action
                    let mut allowed = false;
                    if let Some(group_xml_ids) = groups.as_ref().and_then(Value::as_slice) {
                        for ext_id in group_xml_ids {
                            let Ret::Value(has_group) = recs
                                .env()
                                .user()
                                .call("has_group", &[ext_id.clone()], &Object::new())
                                .await?
                            else {
                                return Err(OdooError::internal("has_group() did not return a value"));
                            };
                            if has_group.is_truthy() {
                                allowed = true;
                                break;
                            }
                        }
                    }
                    if !allowed {
                        continue;
                    }
                }
                // res_model = action.pop('res_model', None)
                let res_model = action.shift_remove("res_model");
                if res_model.as_ref().map(Value::is_truthy).unwrap_or(false) {
                    let res_model_name = res_model.as_ref().and_then(Value::as_str).unwrap_or("").to_string();
                    // the user won't be able to read records when the model
                    // does not exist or grants no read access
                    let can_read = recs.env().contains_model(&res_model_name)
                        && recs.model(&res_model_name).has_access("read").await?;
                    if !can_read {
                        continue;
                    }
                }
                actions.push(Value::Object(action));
            }
            if !actions.is_empty() {
                result.insert(action_type.clone(), Value::Array(actions));
            }
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_get_bindings(model_name)` --
    /// `@api.ormcache('model_name', 'self.env.lang')`: discard unauthorized
    /// actions, and read action definitions (ir_actions.py:168).
    async fn actions_get_bindings_cached(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        p.done()?;
        let env = recs.env();
        env.flush_all().await?;
        let cr = env.cr();
        cr.execute(
            r#"
            SELECT a.id, a.type, a.binding_type
              FROM ir_actions a
              JOIN ir_model m ON a.binding_model_id = m.id
             WHERE m.model = %s
          ORDER BY a.id
        "#,
            &[Value::from(model_name)],
        )
        .await?;
        // result = defaultdict(list)
        let mut result = Object::new();
        for row in cr.fetchall().await? {
            let action_id = row
                .first()
                .and_then(Value::as_i64)
                .ok_or_else(|| OdooError::internal("binding row without id"))?;
            let action_model = row.get(1).and_then(Value::as_str).unwrap_or("").to_string();
            let binding_type = row.get(2).and_then(Value::as_str).unwrap_or("").to_string();
            let action = env.try_model(&action_model)?.sudo(true).browse(vec![Id::Db(action_id)]);
            let mut fields: Vec<&str> = vec!["name", "binding_view_types"];
            for field in ["group_ids", "res_model", "sequence", "domain"] {
                if action.class().field(field).is_some() {
                    fields.push(field);
                }
            }
            match action.read(Some(&fields), "_classic_read").await {
                Err(err) if err.exception_type() == "MissingError" => continue,
                Err(err) => return Err(err),
                Ok(rows) => {
                    let mut action_vals = rows
                        .into_iter()
                        .next()
                        .ok_or_else(|| OdooError::internal("read() returned no row"))?;
                    if action_vals.get("group_ids").map(Value::is_truthy).unwrap_or(false) {
                        // transform the list of ids into a list of xml ids
                        let group_ids = action_vals.ids("group_ids")?;
                        let groups = recs.model("res.groups").browse(group_ids);
                        let pairs = groups.ensure_xml_id(false).await?;
                        let xml_ids: Vec<Value> = pairs
                            .into_iter()
                            .map(|(_record, xml_id)| Value::from(xml_id.unwrap_or_default()))
                            .collect();
                        action_vals.insert("group_ids".to_string(), Value::Array(xml_ids));
                    }
                    if action_vals.contains_key("domain")
                        && !action_vals.get("domain").map(Value::is_truthy).unwrap_or(false)
                    {
                        action_vals.shift_remove("domain");
                    }
                    result
                        .entry(binding_type.clone())
                        .or_insert_with(|| Value::Array(Vec::new()));
                    if let Some(Value::Array(items)) = result.get_mut(&binding_type) {
                        items.push(Value::Object(action_vals));
                    }
                }
            }
        }

        // sort actions by their sequence if sequence available
        if let Some(Value::Array(action_rows)) = result.get_mut("action") {
            action_rows.sort_by(|a, b| {
                let default_sequence = Value::Int(0);
                let a_sequence = a.get("sequence").unwrap_or(&default_sequence);
                let b_sequence = b.get("sequence").unwrap_or(&default_sequence);
                a_sequence.py_cmp(b_sequence).unwrap_or(std::cmp::Ordering::Equal)
            });
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_for_xml_id(full_xml_id)` -- `@api.model`: returns the action content
    /// for the provided xml_id.
    ///
    /// :param full_xml_id: the namespace-less id of the action (the @id
    ///     attribute from the XML file)
    /// :return: A read() view of the ir.actions.action safe for web use
    /// (ir_actions.py:206)
    async fn actions_for_xml_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let full_xml_id: String = p.get("full_xml_id", String::new())?;
        p.done()?;
        let record = recs.env().ref_(&full_xml_id, true).await?;
        let Some(record) = record else {
            return Err(OdooError::internal(format!(
                "No record found for unique ID '{full_xml_id}'. It may have been deleted."
            )));
        };
        // assert isinstance(self.env[record._name], self.env.registry[self._name])
        let descendants = recs
            .env()
            .registry()
            .descendants(&["ir.actions.actions".to_string()], &["_inherit"])?;
        if record.model_name() != "ir.actions.actions"
            && !descendants.iter().any(|name| name == record.model_name())
        {
            return Err(OdooError::internal(format!(
                "expected an ir.actions.actions record, got a {} record",
                record.model_name()
            )));
        }
        record.call("_get_action_dict", &[], &Object::new()).await
    }
}

method! {
    /// `_get_action_dict()`: returns the action content for the provided
    /// action record (ir_actions.py:217).
    async fn actions_get_action_dict(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let readable_fields = match recs.call("_get_readable_fields", &[], &Object::new()).await? {
            Ret::Value(value) => value,
            _ => return Err(OdooError::internal("_get_readable_fields() did not return a value")),
        };
        let rows = recs.sudo(true).read(None, "_classic_read").await?;
        let mut result = rows
            .into_iter()
            .next()
            .ok_or_else(|| OdooError::internal("_get_action_dict() on an empty recordset"))?;
        // {field: value for field, value in self.sudo().read()[0].items()
        //  if field in readable_fields}
        result.retain(|field, _| {
            readable_fields
                .as_slice()
                .map(|fields| fields.iter().any(|name| name.as_str() == Some(field.as_str())))
                .unwrap_or(false)
        });
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_get_readable_fields()`: return the list of fields that are safe to
    /// read.
    ///
    /// Fetched via /web/action/load or _for_xml_id method
    /// Only fields used by the web client should included
    /// Accessing content useful for the server-side must
    /// be done manually with superuser (ir_actions.py:228)
    async fn actions_get_readable_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(actions_readable_fields_value()))
    }
}
