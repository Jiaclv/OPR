//! Port of `odoo/addons/portal/models/mail_thread.py` (unit portal-mdl-ir_http):
//! the `mail.thread` extension for portal access — the recipients groups of
//! the portal customer, the document hash-signature tokens
//! (`_sign_token` / `_build_sign_token`) and the token/hash validation
//! fallback of `_get_thread_with_access`.
//!
//! The recipients groups are `(group_name, group_func, group_data)` triples
//! whose `group_func` is a Python callable; like the mail addon's port
//! (mail_thread_5/notify.rs, `GroupFunc`), the predicates travel through the
//! `Value` boundary as their own token. The portal one (`lambda pdata:
//! pdata['id'] == customer.id`) is the `"portal_customer"` token, and the
//! matched partner id is carried in the group data under the reserved
//! `portal_customer_id` key the mail side reads — see the status file.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `_mail_post_token_field = 'access_token'` (mail_thread.py:13): token field
/// for external posts, to be overridden. The port keeps it as an associated
/// constant (child models overriding the class attribute need the
/// class-attribute slot the port does not have yet).
pub const MAIL_POST_TOKEN_FIELD: &str = "access_token";

/// `_validate_thread_with_hash_pid(thread, hash, pid)` /
/// `_validate_thread_with_token(thread, token)`
/// (`odoo/addons/portal/utils.py`): the canonical port is
/// `odoo_addon_portal::utils` (unit portal-tls-utils), which is not in this
/// unit crate.
fn validate_thread_with_hash_pid(thread: &Records, hash: Option<String>, pid: Option<i64>) -> OdooResult<bool> {
    let _ = (thread, hash, pid);
    todo!("TODO(port): mail_thread.py:102 uses portal.utils.validate_thread_with_hash_pid (unit portal-tls-utils)")
}

/// See [`validate_thread_with_hash_pid`].
fn validate_thread_with_token(thread: &Records, token: Option<String>) -> OdooResult<bool> {
    let _ = (thread, token);
    todo!("TODO(port): mail_thread.py:102 uses portal.utils.validate_thread_with_token (unit portal-tls-utils)")
}

/// `class MailThread(models.AbstractModel)`, `_inherit = 'mail.thread'`
/// (mail_thread.py:10).
pub struct MailThread;

impl ModelDef for MailThread {
    fn module(&self) -> &'static str {
        "portal"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["mail.thread"]).abstract_()
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_notify_get_recipients_groups", _notify_get_recipients_groups),
            Method::new("_sign_token", _sign_token),
            // @api.model
            Method::new("_build_sign_token", _build_sign_token).model(),
            Method::new("_portal_get_parent_hash_token", _portal_get_parent_hash_token),
            // @api.model
            Method::new("_get_allowed_access_params", _get_allowed_access_params).model(),
            // @api.model
            Method::new("_get_thread_with_access", _get_thread_with_access).model(),
        ]
    }
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

/// The `Value` a dynamic call returned, when it must carry one (`Ret::None`
/// reads as the falsy `False`).
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The database id of a record id value (`record.id` as an int argument).
pub(crate) fn db_id_of(value: &Value, what: &str) -> OdooResult<i64> {
    value
        .to_i64()
        .ok_or_else(|| OdooError::internal(format!("{what} should be a database id, got {value}")))
}

/// `isinstance(self, self.env.registry['portal.mixin'])`: whether the
/// composed class inherits `portal.mixin`. The registry has no ancestry test
/// in the shim, so the membership of the portal.mixin-only method
/// (`_portal_ensure_token`) stands in for it (the convention of the mail
/// units, mail_thread_3/shared.rs::extends_mail_thread).
fn extends_portal_mixin(recs: &Records) -> bool {
    recs.class().method_chain("_portal_ensure_token").is_some()
}

// ---------------------------------------------------------------------------
// The methods, in the order of the Python file
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_notify_get_recipients_groups(self, message, model_description)`
    /// (mail_thread.py:15): the portal-aware recipients groups.
    #[allow(non_snake_case)]
    async fn _notify_get_recipients_groups(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message: Value = p.get("message", Value::Null)?;
        let model_description: Value = p.get("model_description", Value::Bool(false))?;
        p.done()?;
        let _ = &message;
        let _ = &model_description;
        // groups = super()._notify_get_recipients_groups(message, model_description)
        let groups_value = ret_value(
            cx.call_super(recs, args, kwargs).await?,
            "mail.thread._notify_get_recipients_groups",
        )?;
        // if not self:
        //     return groups
        if recs.is_empty() {
            return Ok(Ret::Value(groups_value));
        }
        // portal_enabled = isinstance(self, self.env.registry['portal.mixin'])
        // if not portal_enabled:
        //     return groups
        if !extends_portal_mixin(recs) {
            return Ok(Ret::Value(groups_value));
        }

        // customer = self._mail_get_partners(introspect_fields=False)[self.id]
        let partners_by_id = ret_value(
            recs.call("_mail_get_partners", &[], &vals! {"introspect_fields": false}).await?,
            "mail.thread._mail_get_partners",
        )?;
        let self_id = recs.id()?;
        let customer = partners_by_id.get(&self_id.to_value().to_string()).cloned().ok_or_else(|| {
            OdooError::internal(format!("KeyError: {}", self_id.to_value()))
        })?;
        let mut new_group: Vec<Value> = Vec::new();
        if customer.is_truthy() {
            // sudo: mail.thread - user posting with read access should be able
            // to create token when notifying other customers that need it
            // access_token = self.sudo()._portal_ensure_token()
            let access_token = ret_value(
                recs.sudo(true).call("_portal_ensure_token", &[], &Object::new()).await?,
                "mail.thread._portal_ensure_token",
            )?;
            let mut params = Object::new();
            if access_token.is_truthy() {
                params.insert("access_token".into(), access_token);
            }
            // if sign_token := self._sign_token(customer.id):
            let sign_token =
                ret_value(recs.call("_sign_token", &[customer.clone()], &Object::new()).await?, "mail.thread._sign_token")?;
            if sign_token.is_truthy() {
                params.insert("pid".into(), customer.clone());
                params.insert("hash".into(), sign_token);
            }
            // sudo: mail.thread - user posting with read access should be able
            // to get/create signup token when notifying other customers that
            // need it
            // params.update(customer.sudo().signup_get_auth_param()[customer.id])
            let customer_id = db_id_of(&customer, "the _mail_get_partners customer")?;
            let signup_params = ret_value(
                recs.model("res.partner")
                    .browse(vec![odoo_orm::identifiers::Id::Db(customer_id)])
                    .sudo(true)
                    .call("signup_get_auth_param", &[], &Object::new())
                    .await?,
                "res.partner.signup_get_auth_param",
            )?;
            let auth_params = signup_params.get(&customer.to_string()).cloned().ok_or_else(|| {
                OdooError::internal(format!("KeyError: {customer}"))
            })?;
            if let Some(auth_params) = auth_params.as_object() {
                for (key, value) in auth_params {
                    params.insert(key.clone(), value.clone());
                }
            }
            // access_link = self._notify_get_action_link('view', **params)
            let access_link = ret_value(
                recs.call("_notify_get_action_link", &[v!("view")], &params).await?,
                "mail.thread._notify_get_action_link",
            )?;

            // new_group = [
            //     ('portal_customer', lambda pdata: pdata['id'] == customer.id, {
            //         'active': True,
            //         'button_access': {'url': access_link},
            //         'has_button_access': True,
            //     })
            // ]
            // The predicate travels as the `"portal_customer"` token and the
            // matched partner id as the reserved `portal_customer_id` data
            // entry (see the module docs).
            new_group.push(v!([
                "portal_customer",
                v!("portal_customer"),
                v!({
                    "active": true,
                    "button_access": v!({"url": access_link}),
                    "has_button_access": true,
                    "portal_customer_id": customer.clone(),
                }),
            ]));
        }

        let mut groups = groups_of_value(&groups_value)?;
        // enable portal users that should have access through portal (if not
        // access rights will do their duty)
        // portal_group = next(group for group in groups if group[0] == 'portal')
        // portal_group[2]['active'] = True
        // portal_group[2]['has_button_access'] = True
        let portal_group = groups.iter_mut().find(|group| group.name == "portal")
            .ok_or_else(|| OdooError::internal("StopIteration: no 'portal' group in the recipients groups"))?;
        portal_group.data.insert("active".into(), v!(true));
        portal_group.data.insert("has_button_access".into(), v!(true));

        // return new_group + groups
        let mut result = new_group;
        for group in &groups {
            result.push(group_to_value(group));
        }
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

/// One `(group_name, group_func, group_data)` recipients group (the local
/// shape of the mail addon's `Group`, mail_thread_5/notify.rs).
pub(crate) struct RecipientsGroup {
    pub name: String,
    /// The predicate token (see the module docs).
    pub func: Value,
    pub data: Object,
}

/// The groups a `Value` carries (a list of `[name, func, data]` triples) —
/// the local copy of the mail addon's `groups_of_value`.
pub(crate) fn groups_of_value(value: &Value) -> OdooResult<Vec<RecipientsGroup>> {
    let mut groups = Vec::new();
    for item in value.as_slice().unwrap_or_default().to_vec() {
        let items = item
            .as_slice()
            .map(<[Value]>::to_vec)
            .ok_or_else(|| OdooError::internal("a recipients group should be a [name, func, data] triple"))?;
        if items.len() != 3 {
            return Err(OdooError::internal(
                "a recipients group should contain 3 elements: group_name, group_func, group_data",
            ));
        }
        let name = items[0].to_string();
        groups.push(RecipientsGroup {
            name,
            func: items[1].clone(),
            data: Object::from_value(&items[2])?,
        });
    }
    Ok(groups)
}

/// The groups as the `Value` a registered method returns — the local copy of
/// the mail addon's `groups_to_value`.
pub(crate) fn group_to_value(group: &RecipientsGroup) -> Value {
    Value::from_vec([
        Value::from(group.name.as_str()),
        group.func.clone(),
        Value::Object(group.data.clone()),
    ])
}

odoo_orm::method! {
    /// `_sign_token(self, pid)` (mail_thread.py:60): Generate a secure hash
    /// for this record with the email of the recipient with whom the record
    /// have been shared.
    ///
    /// This is used to determine who is opening the link
    /// to be able for the recipient to post messages on the document's portal
    /// view.
    async fn _sign_token(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let pid: Value = p.get("pid", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        // check token field exists
        // if self._mail_post_token_field not in self._fields:
        //     raise NotImplementedError(_(
        //         "Model %(model_name)s does not support token signature, as it
        //          does not have %(field_name)s field."))
        if recs.class().field(MAIL_POST_TOKEN_FIELD).is_none() {
            return Err(OdooError::internal(format!(
                "Model {} does not support token signature, as it does not have {} field.",
                recs.model_name(),
                MAIL_POST_TOKEN_FIELD,
            )));
        }
        // no token, no signature, easing further checks
        // if not self[self._mail_post_token_field]:
        let token = recs.get(MAIL_POST_TOKEN_FIELD).await?;
        if !token.is_truthy() {
            return Ok(Ret::Value(v!("")));
        }
        // sign token
        // return self._build_sign_token((self.env.cr.dbname, self[self._mail_post_token_field], pid))
        let dbname = recs.env().registry().db_name.clone();
        let token_tuple = Value::Tuple(vec![Value::from(dbname.as_str()), token, pid]);
        let ret = recs.call("_build_sign_token", &[token_tuple], &Object::new()).await?;
        Ok(Ret::Value(ret_value(ret, "mail.thread._build_sign_token")?))
    }
}

odoo_orm::method! {
    /// `_build_sign_token(self, token)` (mail_thread.py:81), `@api.model`:
    /// the HMAC-SHA256 signature of ``token`` with the database secret.
    async fn _build_sign_token(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let token: Value = p.get("token", Value::Null)?;
        p.done()?;
        // secret = self.env["ir.config_parameter"].sudo().get_str("database.secret")
        let secret = ret_value(
            recs.model("ir.config_parameter")
                .sudo(true)
                .call("get_str", &[v!("database.secret")], &Object::new())
                .await?,
            "ir.config_parameter.get_str",
        )?;
        let secret = secret
            .as_str()
            .ok_or_else(|| OdooError::internal("database.secret should be a string"))?;
        // return hmac.new(secret.encode('utf-8'), repr(token).encode('utf-8'),
        //                 hashlib.sha256).hexdigest()
        Ok(Ret::Value(hmac_sha256_hexdigest(secret.as_bytes(), token.py_repr().as_bytes())?.into()))
    }
}

/// `hmac.new(key, msg, hashlib.sha256).hexdigest()`: not in the unit crate's
/// dependency list (`hmac`, `sha2`, `hex` are workspace crates) — the body is
/// a `todo!()` until the portal crate manifest carries them.
fn hmac_sha256_hexdigest(key: &[u8], message: &[u8]) -> OdooResult<String> {
    let _ = (key, message);
    todo!("TODO(port): mail_thread.py:82 needs the hmac/sha2/hex crates (workspace sha2, hmac, hex) added to the portal crate manifest")
}

odoo_orm::method! {
    /// `_portal_get_parent_hash_token(self, pid)` (mail_thread.py:85):
    /// Overridden in models which have M2o 'parent' field and can be shared
    /// on either an individual basis or indirectly in a group via the M2o
    /// record.
    ///
    /// :return: False or logical parent's _sign_token() result
    async fn _portal_get_parent_hash_token(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _pid: Value = p.get("pid", Value::Null)?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!(false)))
    }
}

odoo_orm::method! {
    /// `_get_allowed_access_params(self)` (mail_thread.py:94), `@api.model`:
    /// the base params, plus the portal ones.
    async fn _get_allowed_access_params(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // return super()._get_allowed_access_params() | {'hash', 'pid', 'token'}
        let base = match cx.call_super(recs, args, kwargs).await? {
            Ret::Value(base) => base,
            _ => Err(OdooError::internal(
                "mail.thread._get_allowed_access_params() did not return a value",
            ))?,
        };
        // a Python set travels as a list, first-occurrence order
        let mut params: Vec<Value> = base.as_slice().unwrap_or_default().to_vec();
        for name in ["hash", "pid", "token"] {
            let value = Value::from(name);
            if !params.contains(&value) {
                params.push(value);
            }
        }
        Ok(Ret::Value(Value::from_vec(params)))
    }
}

odoo_orm::method! {
    /// `_get_thread_with_access(self, thread_id, *, hash=None, pid=None,
    /// token=None, **kwargs)` (mail_thread.py:98), `@api.model`.
    async fn _get_thread_with_access(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let thread_id: Value = p.get("thread_id", Value::Null)?;
        let hash: Option<String> = p.opt("hash")?;
        let pid: Option<i64> = p.opt("pid")?;
        let token: Option<String> = p.opt("token")?;
        let (extra_args, extra_kwargs) = p.remaining();
        p.done()?;
        // if thread := super()._get_thread_with_access(thread_id, hash=hash,
        //     pid=pid, token=token, **kwargs):
        //     return thread
        let mut super_kwargs = vals! {
            "thread_id": thread_id.clone(),
            "hash": hash.clone().map(Value::from).unwrap_or(null),
            "pid": pid.map(Value::from).unwrap_or(null),
            "token": token.clone().map(Value::from).unwrap_or(null),
        };
        for (key, value) in extra_kwargs {
            super_kwargs.insert(key, value);
        }
        let mut super_args = extra_args;
        super_args.insert(0, thread_id.clone());
        // if thread := super()._get_thread_with_access(...): return thread
        match cx.call_super(recs, &super_args, &super_kwargs).await? {
            Ret::Records(thread) if !thread.is_empty() => return Ok(Ret::Records(thread)),
            Ret::Value(thread) if thread.is_truthy() => return Ok(Ret::Value(thread)),
            _ => {}
        }
        // thread = self.browse(thread_id).sudo()
        // if validate_thread_with_hash_pid(thread, hash, pid) or
        //    validate_thread_with_token(thread, token):
        //     return thread
        // return self.browse()
        let thread_id = db_id_of(&thread_id, "the thread id")?;
        let thread = recs.browse(vec![odoo_orm::identifiers::Id::Db(thread_id)]).sudo(true);
        if validate_thread_with_hash_pid(&thread, hash, pid)?
            || validate_thread_with_token(&thread, token)?
        {
            return Ok(Ret::Records(thread));
        }
        Ok(Ret::Records(recs.browse(())))
    }
}

/// The classes of this file, for the unit's `defs()`.
pub fn defs() -> Vec<std::sync::Arc<dyn ModelDef>> {
    vec![std::sync::Arc::new(MailThread)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The class attribute and the method registrations of the extension.
    #[test]
    fn extension_shape() {
        assert_eq!(MAIL_POST_TOKEN_FIELD, "access_token");
        let methods = MailThread.methods();
        assert_eq!(
            methods.iter().map(|m| m.name).collect::<Vec<_>>(),
            [
                "_notify_get_recipients_groups",
                "_sign_token",
                "_build_sign_token",
                "_portal_get_parent_hash_token",
                "_get_allowed_access_params",
                "_get_thread_with_access",
            ],
        );
        // @api.model on the three model-level methods
        let model_methods: Vec<&str> = methods.iter().filter(|m| m.flags.model).map(|m| m.name).collect();
        assert_eq!(
            model_methods,
            vec!["_build_sign_token", "_get_allowed_access_params", "_get_thread_with_access"],
        );
    }

    /// The groups (de)serialization, as the mail addon's port defines the
    /// `Value` shape.
    #[test]
    fn groups_value_round_trip() {
        let groups = v!([
            v!(["user", v!("user"), v!({"active": true})]),
            v!(["portal", v!("portal"), v!({"has_button_access": false})]),
        ]);
        let parsed = groups_of_value(&groups).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].name, "user");
        assert_eq!(parsed[0].func, v!("user"));
        assert_eq!(parsed[1].name, "portal");
        assert_eq!(parsed[1].data.get("has_button_access"), Some(&v!(false)));
        // round trip
        let back: Vec<Value> = parsed.iter().map(group_to_value).collect();
        assert_eq!(Value::from_vec(back), groups);
        // a malformed group
        assert!(groups_of_value(&v!([v!(["only-name"])]))
            .err()
            .unwrap()
            .to_string()
            .contains("3 elements"));
    }

    /// `ret_value` reads `Ret::None` as the falsy `False`.
    #[test]
    fn ret_value_none_is_falsy() {
        assert_eq!(ret_value(Ret::None, "x").unwrap(), v!(false));
        assert_eq!(ret_value(Ret::Value(v!(3)), "x").unwrap(), v!(3));
    }
}
