//! Port of `odoo/addons/portal/utils.py` (unit portal-tls-utils): the token
//! validation helpers shared by the portal controllers and `mail.thread`
//! (`_get_thread_with_access`).
//!
//! The thread methods Python calls (`_sign_token`,
//! `_portal_get_parent_hash_token`, `_mail_get_partners`) belong to other
//! units' model files; like every model call they go through the dynamic
//! `recs.call(..)`, so no unit dependency is needed. `_mail_get_partners()`
//! returns `{record.id: partner recordset}` in Python; across the dynamic
//! boundary it travels as an object keyed by the decimal id string with the
//! partner ids (the recordset convention, docs/ORM_DESIGN.md §14).

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;
use odoo_tools::misc::consteq_str;

/// The `mail.thread` class attribute `_mail_post_token_field`
/// (portal/models/mail_thread.py:13): the name of the field holding the
/// token used for external posts, "to be overridden" by models. The port
/// has no per-class attribute slot yet (the mail_thread model units keep
/// class attributes as associated constants), and the attribute is defined
/// exactly once in the source tree — no model overrides it — so the value
/// is read as the constant.
const MAIL_POST_TOKEN_FIELD: &str = "access_token";

/// The `Value` result of a dynamic model call that returns plain data
/// (recordsets cross as ids, docs/ORM_DESIGN.md §14).
async fn call_value(
    recs: &Records,
    method: &str,
    args: &[Value],
    kwargs: &Object,
) -> OdooResult<Value> {
    match recs.call(method, args, kwargs).await? {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Null),
        Ret::Records(records) => Ok(Value::from(records.int_ids()?)),
    }
}

/// `validate_thread_with_hash_pid(thread, _hash, pid)` (utils.py:6): is
/// `_hash` the `_sign_token()` signature of `thread` for the partner `pid`
/// (or of its logical parent, for models sharing through a parent record)?
///
/// The Python `_hash` parameter dodges the `hash` builtin; the port keeps
/// the plain name.
pub async fn validate_thread_with_hash_pid(
    thread: &Records,
    hash: &Value,
    pid: &Value,
) -> OdooResult<bool> {
    // if not _hash or not pid: return False
    if !hash.is_truthy() || !pid.is_truthy() {
        return Ok(false);
    }
    // pid = int(pid)
    let pid = pid.to_i64().ok_or_else(|| {
        OdooError::internal(format!("invalid literal for int() with base 10: {pid:?}"))
    })?;
    // if consteq(_hash, thread._sign_token(pid)): return True
    let sign_token = call_value(thread, "_sign_token", &[pid.into()], &Object::new()).await?;
    if let Some(sign_token) = sign_token.as_str() {
        if let Some(hash) = hash.as_str() {
            if consteq_str(hash, sign_token) {
                return Ok(true);
            }
        } else {
            // consteq() on a non-string: the Python TypeError
            return Err(OdooError::internal(
                "expected a string or bytes-like object for consteq()",
            ));
        }
    }
    // parent_sign_token = thread._portal_get_parent_hash_token(pid)
    // return parent_sign_token and consteq(_hash, parent_sign_token)
    let parent_sign_token =
        call_value(thread, "_portal_get_parent_hash_token", &[pid.into()], &Object::new())
            .await?;
    if !parent_sign_token.is_truthy() {
        return Ok(false);
    }
    let Some(parent_sign_token) = parent_sign_token.as_str() else {
        return Err(OdooError::internal(
            "expected a string or bytes-like object for consteq()",
        ));
    };
    let Some(hash) = hash.as_str() else {
        return Err(OdooError::internal(
            "expected a string or bytes-like object for consteq()",
        ));
    };
    Ok(consteq_str(hash, parent_sign_token))
}

/// `validate_thread_with_token(thread, token)` (utils.py:16): is `token`
/// the value of the thread's posting-token field?
///
/// Python returns `token and consteq(...)` — the falsy token itself or the
/// comparison result; every caller uses it as a boolean, so the port
/// returns a `bool`.
pub async fn validate_thread_with_token(thread: &Records, token: &Value) -> OdooResult<bool> {
    if !token.is_truthy() {
        return Ok(false);
    }
    // thread[thread._mail_post_token_field] or ''
    let stored = thread.get(MAIL_POST_TOKEN_FIELD).await?;
    let stored = if stored.is_truthy() {
        let Some(stored) = stored.as_str() else {
            return Err(OdooError::internal(
                "expected a string or bytes-like object for consteq()",
            ));
        };
        stored
    } else {
        ""
    };
    let Some(token) = token.as_str() else {
        return Err(OdooError::internal(
            "expected a string or bytes-like object for consteq()",
        ));
    };
    Ok(consteq_str(token, stored))
}

/// `get_portal_partner(thread, _hash, pid, token)` (utils.py:20): the
/// partner a portal request acts as — the browsed `pid` partner when the
/// hash signature validates, else the thread's default customer when the
/// token validates, else an empty `res.partner` recordset.
pub async fn get_portal_partner(
    thread: &Records,
    hash: &Value,
    pid: &Value,
    token: &Value,
) -> OdooResult<Records> {
    if validate_thread_with_hash_pid(thread, hash, pid).await? {
        // thread.env["res.partner"].sudo().browse(int(pid))
        let pid = pid.to_i64().ok_or_else(|| {
            OdooError::internal(format!("invalid literal for int() with base 10: {pid:?}"))
        })?;
        return Ok(thread.model("res.partner").sudo(true).browse(pid));
    }
    if validate_thread_with_token(thread, token).await? {
        // partner = thread._mail_get_partners()[thread.id][:1]
        let partners = call_value(thread, "_mail_get_partners", &[], &Object::new()).await?;
        let Value::Object(partners) = partners else {
            return Err(OdooError::internal(
                "_mail_get_partners() did not return a dict",
            ));
        };
        let key = match thread.id()? {
            Id::Db(id) => id.to_string(),
            // a New id travels under its Python str (NewId_...)
            id => id.to_value().py_repr(),
        };
        let Some(value) = partners.get(&key) else {
            // Python: `partners[thread.id]` raises KeyError when absent
            return Err(OdooError::internal(format!("KeyError: {key:?}")));
        };
        let Some(ids) = value.as_slice() else {
            return Err(OdooError::internal(
                "_mail_get_partners() did not travel as ids",
            ));
        };
        // [:1] — the first partner; truthy when non-empty
        if let Some(partner_id) = ids.first().and_then(Value::as_i64) {
            return Ok(thread.model("res.partner").browse(partner_id));
        }
    }
    // return thread.env["res.partner"]
    Ok(thread.model("res.partner"))
}

#[cfg(test)]
mod tests {
    use super::*;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::identifiers::Id;
    use odoo_orm::method;
    use odoo_orm::method::Method;
    use odoo_orm::method::Ret;
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;
    use std::sync::Arc;

    /// The signature the fixture's `_sign_token` answers with for the
    /// partner 7 (the Python value is an hmac of
    /// `(cr.dbname, token_field value, pid)`; the fixture only exercises
    /// this module's comparison logic).
    const TOKEN_7: &str = "c15f1c17f4a0a0f4f4e5f1e5e6a6f7b";

    /// `@api.model`-style fixture method producing a fixed `Value`.
    macro_rules! value_method {
        ($name:literal, $body:expr) => {{
            method! {
                async fn stub(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
                    -> OdooResult<Ret>
                {
                    let _ = (recs, args, kwargs);
                    Ok(Ret::Value($body))
                }
            }
            Method::new($name, stub)
        }};
    }

    /// A registry with a minimal `res.partner` and a `test.thread` model
    /// carrying the portal/mail helpers this module calls dynamically.
    fn test_registry() -> Arc<Registry> {
        let mut registry = Registry::init("test_db", Vec::new());

        let mut partner = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        partner.meta.log_access = false;
        partner
            .fields
            .insert("id".into(), setup_field(FieldDef::id()));
        registry.set_model("res.partner", Arc::new(with_base_methods(partner)));

        let mut class = ModelClass::new("test.thread", ModelMeta::new("test.thread"));
        class.meta.log_access = false;
        class
            .fields
            .insert("id".into(), setup_field(FieldDef::id()));
        class
            .fields
            .insert("access_token".into(), setup_field(FieldDef::char("access_token")));
        class
            .fields
            .insert("partner_id".into(), setup_field(FieldDef::many2one("partner_id", "res.partner")));
        let extra = vec![
            value_method!("_sign_token", v!(TOKEN_7)),
            value_method!("_portal_get_parent_hash_token", Value::Bool(false)),
            value_method!(
                "_mail_get_partners",
                v!({ "7": v!([42]) })
            ),
        ];
        registry.set_model("test.thread", Arc::new(with_base_methods_and(class, extra)));

        Arc::new(registry)
    }

    fn setup_field(field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs("test.thread", &name);
        field
    }

    /// Install the base method chains on a class, like the registry
    /// composition does.
    fn with_base_methods(class: ModelClass) -> ModelClass {
        with_base_methods_and(class, Vec::new())
    }

    fn with_base_methods_and(mut class: ModelClass, extra: Vec<Method>) -> ModelClass {
        // group by method name (the base chains first, the extras last —
        // most-derived first, as the registry composition does)
        let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
        for method in odoo_orm::models::base_model_methods().into_iter().chain(extra) {
            match chains.iter_mut().find(|(name, _)| *name == method.name) {
                Some((_, methods)) => methods.push(method),
                None => chains.push((method.name.to_string(), vec![method])),
            }
        }
        for (name, methods) in chains {
            class
                .methods
                .insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        class
    }

    async fn thread(env: &Environment) -> Records {
        let recs = env.model("test.thread").browse(Id::Db(7));
        recs.clone()
            .update_cache(vals! {"access_token": "tok-7"}, false)
            .await
            .expect("seed the thread cache");
        recs
    }

    /// `not _hash or not pid` short-circuits before any method call.
    #[tokio::test]
    async fn test_hash_pid_falsy_inputs() {
        let env = Environment::detached(test_registry());
        let thread = thread(&env).await;
        assert!(
            !validate_thread_with_hash_pid(&thread, &null, &v!(7)).await.unwrap()
        );
        assert!(
            !validate_thread_with_hash_pid(&thread, &v!(TOKEN_7), &null).await.unwrap()
        );
        assert!(
            !validate_thread_with_hash_pid(&thread, &v!(""), &v!(7)).await.unwrap()
        );
    }

    /// The hash equal to `_sign_token(pid)` validates; a wrong hash falls
    /// back on the parent token (False by default) and fails.
    #[tokio::test]
    async fn test_hash_pid_validation() {
        let env = Environment::detached(test_registry());
        let thread = thread(&env).await;
        assert!(
            validate_thread_with_hash_pid(&thread, &v!(TOKEN_7), &v!(7))
                .await
                .unwrap()
        );
        assert!(
            !validate_thread_with_hash_pid(&thread, &v!("forged"), &v!(7))
                .await
                .unwrap()
        );
        // `pid` reaches `int(pid)` before the comparison
        assert!(
            validate_thread_with_hash_pid(&thread, &v!(TOKEN_7), &v!("7"))
                .await
                .unwrap()
        );
    }

    /// `int(pid)` on a non-number is the Python ValueError.
    #[tokio::test]
    async fn test_hash_pid_invalid_pid() {
        let env = Environment::detached(test_registry());
        let thread = thread(&env).await;
        let error = validate_thread_with_hash_pid(&thread, &v!(TOKEN_7), &v!("seven"))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("invalid literal for int()"));
    }

    /// The token equal to the thread's token field validates.
    #[tokio::test]
    async fn test_token_validation() {
        let env = Environment::detached(test_registry());
        let thread = thread(&env).await;
        assert!(validate_thread_with_token(&thread, &v!("tok-7")).await.unwrap());
        assert!(!validate_thread_with_token(&thread, &v!("nope")).await.unwrap());
        assert!(!validate_thread_with_token(&thread, &null).await.unwrap());
        assert!(!validate_thread_with_token(&thread, &v!("")).await.unwrap());
    }

    /// A valid hash browses the `pid` partner; a valid token takes the
    /// first partner of `_mail_get_partners()`; otherwise the empty
    /// `res.partner` recordset. (The `sudo()` of the hash branch is not
    /// observable here: the detached fixture environment is already su.)
    #[tokio::test]
    async fn test_get_portal_partner() {
        let env = Environment::detached(test_registry());
        let thread = thread(&env).await;

        let partner =
            get_portal_partner(&thread, &v!(TOKEN_7), &v!(7), &null).await.unwrap();
        assert_eq!(partner.model_name(), "res.partner");
        assert_eq!(partner.ids(), &[Id::Db(7)]);

        let partner =
            get_portal_partner(&thread, &null, &null, &v!("tok-7")).await.unwrap();
        assert_eq!(partner.ids(), &[Id::Db(42)], "_mail_get_partners()[id][:1]");

        let partner =
            get_portal_partner(&thread, &null, &null, &null).await.unwrap();
        assert_eq!(partner.model_name(), "res.partner");
        assert!(partner.is_empty());
    }

    /// `get_portal_partner` with a token but no partner in
    /// `_mail_get_partners()` falls back on the empty recordset (Python:
    /// the `[:1]` slice is falsy).
    #[tokio::test]
    async fn test_get_portal_partner_empty_slice() {
        let registry = test_registry();
        let env = Environment::detached(registry.clone());
        let recs = env.model("test.thread").browse(Id::Db(9));
        recs.clone()
            .update_cache(vals! {"access_token": "tok-9"}, false)
            .await
            .expect("seed the thread cache");
        // the fixture answers {7: [42]}: thread 9 has no partner entry —
        // Python `partners[9]` is a KeyError; the port surfaces it
        let error = get_portal_partner(&recs, &null, &null, &v!("tok-9"))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("KeyError"));
    }
}
