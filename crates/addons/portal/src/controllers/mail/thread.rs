//! Port of `odoo/addons/portal/controllers/thread.py` (unit portal-ctl-mail).
//!
//! Two controllers extend the mail addon's controllers:
//!
//! - `PortalThreadController` (a `ThreadController`): the author of a message
//!   posted through the portal is the portal partner resolved from the
//!   thread's token, and a portal partner may edit their own messages;
//! - `PortalWebClientController` (a `WebclientController`): the chatter fetch
//!   and init store handlers serve the share/portal view of a thread's
//!   messages (`/mail/chatter_fetch`, `/portal/chatter_init`).
//!
//! STATUS: partial — the `super()` targets and the mail webclient helpers are
//! unit `mail-controllers`, `get_portal_partner` is unit `portal-tls-utils`,
//! and the `mail.tools.discuss.Store` machinery is unit `mail-tls-discuss`;
//! all of those seams are `todo!()`s. The message-fetch domain helpers are
//! fully ported.

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

use super::ret_value;

/// `_prepare_message_data(post_data, *, thread, from_create=True, **kwargs)`
/// (thread.py:15): a message created by a public user through the portal is
/// posted as the portal partner resolved from the thread's token.
pub(crate) async fn _prepare_message_data(
    post_data: Object,
    thread: &Records,
    from_create: bool,
    kwargs: &Object,
) -> OdooResult<Object> {
    let _ = (post_data, thread, from_create, kwargs);
    todo!(
        "TODO(port): thread.py:16 uses \
         mail.controllers.thread.ThreadController._prepare_message_data \
         (unit mail-controllers) and odoo.addons.portal.utils.get_portal_partner \
         (unit portal-tls-utils)"
    )
}

/// `_can_edit_message(message, hash=None, pid=None, token=None, **kwargs)`
/// (thread.py:25): the portal partner of the thread may edit their own
/// messages.
pub(crate) async fn _can_edit_message(
    message: &Records,
    hash: Option<&str>,
    pid: Option<&Value>,
    token: Option<&Value>,
    kwargs: &Object,
) -> OdooResult<bool> {
    let _ = (hash, pid, token, kwargs);
    let model = message.get("model").await?;
    let res_id = message.get("res_id").await?;
    let is_public = ret_value(
        message
            .env()
            .user()
            .call("_is_public", &[], &Object::new())
            .await?,
    )?
    .is_truthy();
    if model.is_truthy() && res_id.is_truthy() && is_public {
        let _thread = message
            .env()
            .model(model.as_str().unwrap_or_default())
            .browse(res_id.to_i64().unwrap_or(0));
        // partner = get_portal_partner(thread, _hash=hash, pid=pid, token=token)
        todo!(
            "TODO(port): thread.py:28 uses odoo.addons.portal.utils.get_portal_partner \
             (unit portal-tls-utils)"
        );
    }
    todo!(
        "TODO(port): thread.py:31 uses \
         mail.controllers.thread.ThreadController._can_edit_message \
         (unit mail-controllers)"
    )
}

/// The `/mail/chatter_fetch` store handler (thread.py:36, decorated
/// `@store_handler("/mail/chatter_fetch", audience="everyone")`).
///
/// The `Store` crosses as its token value (the convention of unit
/// mail-tls-store_handler). The Python body:
///
/// - `thread = ThreadController._get_thread_with_access(thread_model,
///   thread_id, token=access_params.get('token'))`; an empty thread returns;
/// - a public user with a valid portal token on the thread puts
///   `portal_data` (the portal partner and the thread) in the request
///   context;
/// - `domain = self._setup_portal_message_fetch_extra_domain(params)
///   & self._get_portal_message_fetch_domain(thread)`;
/// - `messages = self._resolve_messages(store, domain=domain, thread=thread,
///   fetch_params=fetch_params, add_to_store=False, sudo=True)` (the mail
///   webclient controller);
/// - `messages.portal_message_format(options=params)` values go into the
///   store (`store.add_model_values("mail.message", message_data)`).
pub async fn store_mail_chatter_fetch(
    store: &Value,
    thread_model: &str,
    thread_id: i64,
    fetch_params: Option<&Value>,
    access_params: Option<&Object>,
    params: &Object,
) -> OdooResult<()> {
    let _ = (store, fetch_params, params);
    let access_params = access_params.cloned().unwrap_or_default();
    let _ = access_params.get("token").cloned().unwrap_or(null);
    let _ = (thread_model, thread_id);
    todo!(
        "TODO(port): thread.py:46 uses \
         mail.controllers.thread.ThreadController._get_thread_with_access \
         (unit mail-controllers), \
         mail.controllers.webclient.WebclientController._resolve_messages \
         (unit mail-controllers) and mail.tools.discuss.Store (unit mail-tls-discuss)"
    )
}

/// The `/portal/chatter_init` store handler (thread.py:79, decorated
/// `@store_handler("/portal/chatter_init", audience="everyone",
/// readonly=False)`).
///
/// The Python body: the user's `_store_init_global_fields` globals go into
/// the store; a website publisher gets `is_user_publisher` on their partner;
/// the thread (fetched with the access params) is added with
/// `_store_portal_thread_fields`.
pub async fn store_portal_chatter_init(
    store: &Value,
    thread_id: i64,
    thread_model: &str,
    access_params: Option<&Object>,
) -> OdooResult<()> {
    let _ = (store, thread_id, thread_model, access_params);
    todo!(
        "TODO(port): thread.py:88 uses mail.tools.discuss.Store.add_global_values \
         (unit mail-tls-discuss)"
    )
}

/// `_store_portal_thread_fields(res: Store.FieldList, access_params)`
/// (thread.py:104): the thread attributes of the chatter init (`can_react`,
/// `display_name`, `hasReadAccess`, the portal partner of a public user).
///
/// `Store.FieldList` and its `attr`/`one`/`from_method` builders are unit
/// mail-tls-discuss; the value crosses as the field-list token.
pub(crate) async fn _store_portal_thread_fields(res: &Value, access_params: &Object) -> OdooResult<()> {
    let _ = (res, access_params);
    todo!(
        "TODO(port): thread.py:106 uses odoo.addons.portal.utils.get_portal_partner \
         (unit portal-tls-utils) and mail.tools.discuss.Store.FieldList \
         (unit mail-tls-discuss)"
    )
}

/// `_get_portal_message_fetch_domain(records)` (thread.py:156): the domain of
/// the messages visible in a shared/portal context — only the non-internal,
/// non-empty messages of the share/portal types.
pub(crate) async fn _get_portal_message_fetch_domain(records: &Records) -> OdooResult<Domain> {
    let empty_kwargs = Object::new();
    let model_domain = Domain::new(&v!([
        v!(["model", "=", records.model_name()]),
        v!(["res_id", "in", records.int_ids()?]),
    ]))?;
    let message_types = ret_value(
        records
            .call("_get_customer_portal_message_types", &[], &empty_kwargs)
            .await?,
    )?;
    let types_domain = Domain::leaf(&v!("message_type"), &v!("in"), &message_types)?;
    let empty_domain = match records
        .env()
        .model("mail.message")
        .call("_get_empty_domain", &[], &empty_kwargs)
        .await?
    {
        Ret::Value(value) => Domain::new(&value)?,
        _ => {
            return Err(OdooError::internal(
                "mail.message._get_empty_domain() did not return a domain",
            ))
        }
    };
    let share_domain = match records.call("_get_share_message_domain", &[], &empty_kwargs).await? {
        Ret::Value(value) => Domain::new(&value)?,
        _ => {
            return Err(OdooError::internal(
                "_get_share_message_domain() did not return a domain",
            ))
        }
    };
    Ok(model_domain
        .and_(types_domain)
        .and_(empty_domain.not())
        .and_(share_domain))
}

/// `_setup_portal_message_fetch_extra_domain(data)` (thread.py:169): no
/// extra domain by default (the override hook of the website addon).
pub(crate) fn _setup_portal_message_fetch_extra_domain(_data: &Object) -> Domain {
    Domain::true_()
}

#[cfg(test)]
mod tests {
    use super::*;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::identifiers::Id;
    use odoo_orm::method;
    use odoo_orm::method::Method;
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;
    use std::sync::Arc;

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

    /// A registry with a `test.portal.thread` carrying the two portal domain
    /// helpers, and a `mail.message` with `_get_empty_domain`.
    fn test_registry() -> Arc<Registry> {
        let mut registry = Registry::init("test_db", Vec::new());

        let mut thread = ModelClass::new("test.portal.thread", ModelMeta::new("test.portal.thread"));
        thread.meta.log_access = false;
        thread.fields.insert("id".into(), FieldDef::id());
        let extra = vec![
            // `_get_customer_portal_message_types()`: the portal message types
            value_method!(
                "_get_customer_portal_message_types",
                v!(["email", "comment"])
            ),
            // `_get_share_message_domain()`: the share-only messages
            value_method!(
                "_get_share_message_domain",
                v!([v!(["subtype_id", "=", 1])])
            ),
        ];
        registry.set_model("test.portal.thread", Arc::new(with_base_methods(thread, extra)));

        let mut message = ModelClass::new("mail.message", ModelMeta::new("mail.message"));
        message.meta.log_access = false;
        message.fields.insert("id".into(), FieldDef::id());
        registry.set_model(
            "mail.message",
            Arc::new(with_base_methods(
                message,
                // `_get_empty_domain()`: the empty-bodied messages
                vec![value_method!("_get_empty_domain", v!([v!(["body", "in", v!([false, ""])])]))],
            )),
        );

        Arc::new(registry)
    }

    /// Install the base method chains on a class, like the registry
    /// composition does (the extras are the most-derived implementations).
    fn with_base_methods(mut class: ModelClass, extra: Vec<Method>) -> ModelClass {
        let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
        for method in odoo_orm::models::base_model_methods().into_iter().chain(extra) {
            match chains.iter_mut().find(|(name, _)| *name == method.name) {
                Some((_, methods)) => methods.push(method),
                None => chains.push((method.name.to_string(), vec![method])),
            }
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        class
    }

    /// The fetch domain: `(model & res_id) & message_type in ... &
    /// ~mail.message._get_empty_domain() & _get_share_message_domain()`.
    #[tokio::test]
    async fn test_get_portal_message_fetch_domain() {
        let env = Environment::detached(test_registry());
        let records = env.model("test.portal.thread").browse(vec![Id::Db(11), Id::Db(12)]);

        let domain = _get_portal_message_fetch_domain(&records).await.unwrap();
        // `~domain` of a single-condition domain is the inverted condition
        // (`not in`), like Python's `Condition.__invert__`
        assert_eq!(
            Value::Array(domain.iter_legacy()),
            v!([
                "&", "&", "&", "&",
                v!(["model", "=", "test.portal.thread"]),
                v!(["res_id", "in", v!([11, 12])]),
                v!(["message_type", "in", v!(["email", "comment"])]),
                v!(["body", "not in", v!([false, ""])]),
                v!(["subtype_id", "=", 1]),
            ])
        );
    }

    /// `_setup_portal_message_fetch_extra_domain`: the TRUE domain by
    /// default.
    #[test]
    fn test_setup_portal_message_fetch_extra_domain() {
        let domain = _setup_portal_message_fetch_extra_domain(&Object::new());
        assert!(domain.is_true());
    }
}
