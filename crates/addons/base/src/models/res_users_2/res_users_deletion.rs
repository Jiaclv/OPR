//! Port of `odoo/addons/base/models/res_users_deletion.py` (unit
//! base-res-users-2).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `_logger = logging.getLogger(__name__)` -- the port emits through
/// `odoo::logging::Logger` (the logger name is the Python one).
fn _logger() -> odoo::logging::Logger {
    odoo::logging::Logger::new("odoo.addons.base.models.res_users_deletion")
}

/// The `Ret` of an internal call as a plain `Value` (`None` becomes `null`).
async fn call_value(recs: &Records, method: &str, args: &[Value], kwargs: &Object) -> OdooResult<Value> {
    match recs.call(method, args, kwargs).await? {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(null),
        Ret::Records(_) => Err(OdooError::internal(format!(
            "{}.{} returned a recordset where a value was expected",
            recs.model_name(),
            method,
        ))),
    }
}

/// The bound method `self.env['ir.cron']._commit_progress`
/// (res_users_deletion.py:53), as a call.
async fn commit_progress(recs: &Records, count: i64, remaining: Option<i64>) -> OdooResult<Value> {
    let mut kwargs = Object::new();
    if let Some(remaining) = remaining {
        kwargs.insert("remaining".to_string(), Value::from(remaining));
    }
    call_value(&recs.model("ir.cron"), "_commit_progress", &[Value::from(count)], &kwargs).await
}

/// `class ResUsersDeletion(models.Model)` (res_users_deletion.py:11): user
/// deletion requests.
///
/// Those requests are logged in a different model to keep a trace of this
/// action and the deletion is done in a CRON. Indeed, removing a user can be
/// a heavy operation on large database (because of create_uid, write_uid on
/// each model, which are not always indexed). This model just remove the
/// users added in the deletion queue, remaining code must deal with other
/// consideration (archiving, blacklist email...).
pub struct ResUsersDeletion;

impl ModelDef for ResUsersDeletion {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.users.deletion") // _name
            .description("Users Deletion Request") // _description
            .rec_name("user_id") // _rec_name
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // Integer field because the related user might be deleted from the
            // database
            FieldDef::many2one("user_id", "res.users").string("User").ondelete("set null"),
            FieldDef::integer("user_id_int")
                .string("User Id")
                .compute("_compute_user_id_int")
                .store(true),
            FieldDef::selection(
                "state",
                SelectionSpec::Static(vec![
                    ("todo".to_string(), "To Do".to_string()),
                    ("done".to_string(), "Done".to_string()),
                    ("fail".to_string(), "Failed".to_string()),
                ]),
            )
            .string("State")
            .required(true)
            .default(v!("todo")),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_user_id_int", _compute_user_id_int).depends(&["user_id"]),
            Method::new("_gc_portal_users", _gc_portal_users).model(),
        ]
    }
}

method! {
    /// `@api.depends('user_id') def _compute_user_id_int(self)`
    /// (res_users_deletion.py:31).
    async fn _compute_user_id_int(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for user_deletion in recs.iter() {
            let user_id = user_deletion.get("user_id").await?;
            if user_id.is_truthy() {
                user_deletion.set("user_id_int", user_id.to_id().unwrap_or(0)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_gc_portal_users(self, batch_size=50)` (res_users_deletion.py:37):
    /// remove the portal users that asked to deactivate their account (see
    /// `<res.users>::_deactivate_portal_user`).
    ///
    /// Removing a user can be an heavy operation on large database (because
    /// of create_uid, write_uid on each models, which are not always
    /// indexed). Because of that, this operation is done in a CRON.
    async fn _gc_portal_users(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let batch_size: i64 = p.get("batch_size", 50)?;
        p.done()?;

        let domain = v!([v!(["state", "=", "todo"])]);
        let delete_requests = recs.search(&domain, 0, None, None).await?;

        // filter the requests related to a deleted user
        let done_requests = delete_requests
            .filtered(|request| Box::pin(async move { Ok(!request.get("user_id").await?.is_truthy()) }))
            .await?;
        done_requests.set("state", "done").await?;

        let todo_requests = delete_requests.difference(&done_requests)?;
        call_value(
            &recs.model("ir.cron"),
            "_commit_progress",
            &[Value::from(done_requests.len() as i64)],
            &vals! {"remaining": todo_requests.len() as i64},
        )
        .await?;

        for delete_request in todo_requests.slice(0, Some(batch_size.max(0) as usize)).iter() {
            let delete_request = delete_request
                .try_lock_for_update(false, None)
                .await?
                .filtered(|d| Box::pin(async move { Ok(d.get("state").await?.as_str() == Some("todo")) }))
                .await?;
            if delete_request.is_empty() {
                continue;
            }
            let user = delete_request.recs("user_id").await?;
            let user_name = user.get("name").await?;
            let partner = user.recs("partner_id").await?;
            let requester_name = delete_request.recs("create_uid").await?.get("name").await?;

            // Step 1: Delete User
            let result = user.unlink().await;
            match result {
                Ok(()) => {
                    _logger().info(format!(
                        "User #{} {}, deleted. Original request from {}.",
                        user.id()?.to_value(),
                        user_name.py_repr(),
                        requester_name.py_repr(),
                    ));
                    delete_request.set("state", "done").await?;
                    let progressed = commit_progress(recs, 1, None).await?;
                    if !progressed.is_truthy() {
                        break;
                    }
                }
                Err(error) => {
                    recs.model("ir.cron").call("_rollback_progress", &[], &Object::new()).await?;
                    _logger().error(format!(
                        "User #{} {} could not be deleted. Original request from {}. Related error: {}",
                        user.id()?.to_value(),
                        user_name.py_repr(),
                        requester_name.py_repr(),
                        error,
                    ));
                    delete_request.set("state", "fail").await?;
                    // commit and progress even when failed
                    let progressed = commit_progress(recs, 1, None).await?;
                    if progressed.is_truthy() {
                        continue;
                    } else {
                        break;
                    }
                }
            }

            // Step 2: Delete Linked Partner
            //         Could be impossible if the partner is linked to a SO for example
            let result = partner.unlink().await;
            match result {
                Ok(()) => {
                    _logger().info(format!(
                        "Partner #{} {}, deleted. Original request from {}.",
                        partner.id()?.to_value(),
                        user_name.py_repr(),
                        requester_name.py_repr(),
                    ));
                    let progressed = commit_progress(recs, 0, None).await?;
                    if !progressed.is_truthy() {
                        break;
                    }
                }
                Err(error) => {
                    recs.model("ir.cron").call("_rollback_progress", &[], &Object::new()).await?;
                    _logger().warning(format!(
                        "Partner #{} {} could not be deleted. Original request from {}. Related error: {}",
                        partner.id()?.to_value(),
                        user_name.py_repr(),
                        requester_name.py_repr(),
                        error,
                    ));
                    // just check if we should stop
                    let progressed = commit_progress(recs, 0, None).await?;
                    if !progressed.is_truthy() {
                        break;
                    }
                }
            }
        }
        Ok(Ret::None)
    }
}

/// The classes of this Python file, for `res_users_2::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(ResUsersDeletion)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::environments::Environment;

    /// A registry with the composed class of this unit and the `res.users`
    /// comodel of `user_id`. The fields get their `setup_attrs`, like the
    /// registry composition does.
    fn test_env() -> Environment {
        let mut registry = odoo_orm::registry::Registry::init("unit_base_res_users_deletion", Vec::new());
        let def = ResUsersDeletion;
        let mut class = odoo_orm::model_class::ModelClass::new("res.users.deletion", def.meta());
        for mut field in def.fields() {
            let name = field.name.clone();
            field.setup_attrs("res.users.deletion", &name);
            class.fields.insert(name, field);
        }
        let mut order: Vec<&'static str> = Vec::new();
        let mut grouped: std::collections::HashMap<&'static str, Vec<Method>> = std::collections::HashMap::new();
        for method in def.methods() {
            let chain = grouped.entry(method.name).or_insert_with(|| {
                order.push(method.name);
                Vec::new()
            });
            chain.push(method);
        }
        for name in order {
            let methods = grouped.remove(name).expect("grouped methods");
            class.methods.insert(name.to_string(), Arc::new(odoo_orm::model_class::MethodChain::from_methods(methods)));
        }
        registry.set_model("res.users.deletion", Arc::new(class));
        let mut users = odoo_orm::model_class::ModelClass::new("res.users", odoo_orm::model_class::ModelMeta::new("res.users"));
        let mut id_field = odoo_orm::fields::FieldDef::id();
        id_field.setup_attrs("res.users", "id");
        users.fields.insert("id".to_string(), id_field);
        let mut name_field = odoo_orm::fields::FieldDef::char("name");
        name_field.setup_attrs("res.users", "name");
        users.fields.insert("name".to_string(), name_field);
        registry.set_model("res.users", Arc::new(users));
        Environment::detached(Arc::new(registry))
    }

    // The compute of `user_id_int`: set when the user exists, untouched
    // otherwise (res_users_deletion.py:31).
    #[tokio::test]
    async fn test_compute_user_id_int() {
        let env = test_env();
        let deletion = env.model("res.users.deletion");

        // a request related to an existing user: user_id_int is the user id
        let record = deletion
            .new_record(vals! {"user_id": v!(42), "state": "todo"}, None, None)
            .await
            .expect("new record");
        let mut cx = odoo_orm::method::MethodCtx::new(Arc::new(odoo_orm::model_class::MethodChain::from_methods(
            vec![Method::new("_compute_user_id_int", _compute_user_id_int)],
        )), 0);
        _compute_user_id_int(&record, &[], &Object::new(), &mut cx).await.expect("compute");
        assert_eq!(record.get("user_id_int").await.expect("get"), v!(42));

        // a request whose user is already deleted: user_id_int stays unset
        let record = deletion
            .new_record(vals! {"user_id": null, "state": "todo"}, None, None)
            .await
            .expect("new record");
        _compute_user_id_int(&record, &[], &Object::new(), &mut cx).await.expect("compute");
        assert!(!record.get("user_id_int").await.expect("get").is_truthy());

        // a second compute of the same record keeps working
        let record = deletion
            .new_record(vals! {"user_id": v!(7), "state": "todo"}, None, None)
            .await
            .expect("new record");
        _compute_user_id_int(&record, &[], &Object::new(), &mut cx).await.expect("compute");
        _compute_user_id_int(&record, &[], &Object::new(), &mut cx).await.expect("compute");
        assert_eq!(record.get("user_id_int").await.expect("get"), v!(7));
    }
}
