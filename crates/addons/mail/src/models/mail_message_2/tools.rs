//! Port of the TOOLS section of `mail.message`
//! (`odoo/addons/mail/models/mail_message.py` lines 1508-1600, unit
//! mail-mdl-mail_message_2): `_filter_empty` (line 1512), `_get_empty_domain`
//! (line 1518), `_get_reply_to` (line 1532), `_get_message_id` (line 1546),
//! `_is_thread_message` (line 1557), `_invalidate_documents` (line 1564),
//! `_records_by_model_name` (line 1580) and `_record_by_message` (line 1594).

use std::collections::{BTreeMap, BTreeSet};

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};
use odoo_orm::model_classes::descendants_of;
use odoo_orm::records::Records;
use odoo_tools::mail::{generate_tracking_message_id, is_html_empty};

/// `_records_by_model_name(self)` (mail_message.py:1580): the records the
/// messages point to, per model.
///
/// Deviation from the Python: the port keeps no prefetch sequence on
/// recordsets (`Records::with_prefetch` is the identity, contract §6), so the
/// `_prefetch_ids` bookkeeping of the Python method is dropped.
pub(crate) async fn records_by_model_name_impl(recs: &Records) -> OdooResult<Vec<(String, Records)>> {
    let mut ids_by_model: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
    // Python: `prefetch_messages = self | self.browse(self._prefetch_ids)`
    let prefetch_messages = recs.clone();
    // prefetch read in sudo because we may have access to only part of the prefetch
    // (mail_message.py:1584)
    for message in prefetch_messages.sudo(true).filtered(|m| {
        Box::pin(async move {
            Ok(m.get("model").await?.is_truthy() && m.get("res_id").await?.is_truthy())
        })
    })
    .await?
    .iter()
    {
        let model = message.get("model").await?.to_string();
        let res_id = message.get("res_id").await?.as_i64().unwrap_or_default();
        // Python: `target = ids_by_model if message in self else prefetch_ids_by_model`
        if recs.contains(&message)? {
            ids_by_model.entry(model).or_default().insert(res_id);
        }
    }
    let mut result = Vec::with_capacity(ids_by_model.len());
    for (model_name, ids) in ids_by_model {
        let ids: Vec<Id> = ids.into_iter().map(Id::Db).collect();
        let records = recs.env().model(&model_name).browse(ids);
        result.push((model_name, records));
    }
    Ok(result)
}

odoo_orm::method! {
    /// `_records_by_model_name(self)` (mail_message.py:1580): Python returns a
    /// dict of recordsets; a `Records` cannot be stored in a `Value`
    /// (contract §14), so the registered form returns ``{model: [ids]}``.
    pub(crate) async fn _records_by_model_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut result = Object::new();
        for (model_name, records) in records_by_model_name_impl(recs).await? {
            result.insert(model_name, Value::from_vec(records.int_ids()?.into_iter().map(Value::Int)));
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

/// `_record_by_message(self)` (mail_message.py:1594): the record each message
/// points to, as `(message, record)` pairs in the order of `self` (the Python
/// dict is keyed by the message recordset singleton).
pub(crate) async fn record_by_message_impl(recs: &Records) -> OdooResult<Vec<(Records, Records)>> {
    let mut result = Vec::new();
    for message in recs
        .filtered(|m| {
            Box::pin(async move { Ok(m.get("model").await?.is_truthy() && m.get("res_id").await?.is_truthy()) })
        })
        .await?
        .iter()
    {
        let model = message.get("model").await?.to_string();
        let res_id = message.get("res_id").await?.as_i64().unwrap_or_default();
        let record = recs.env().model(&model).browse(vec![Id::Db(res_id)]);
        result.push((message.clone(), record));
    }
    Ok(result)
}

odoo_orm::method! {
    /// `_record_by_message(self)` (mail_message.py:1594): the registered form
    /// returns ``{message_id: record_ids}`` (the Python dict is keyed by the
    /// message recordset singleton, which cannot travel in a `Value`).
    pub(crate) async fn _record_by_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut result = Object::new();
        for (message, record) in record_by_message_impl(recs).await? {
            let message_id = message.id()?.as_i64().unwrap_or_default().to_string();
            result.insert(message_id, Value::from_vec(record.int_ids()?.into_iter().map(Value::Int)));
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

odoo_orm::method! {
    /// `_filter_empty(self)` (mail_message.py:1512): Return subset of "void"
    /// messages.
    pub(crate) async fn _filter_empty(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let domain = get_empty_domain_impl(recs).await?;
        recs.filtered_domain(&domain)
            .await?
            .filtered(|m| {
                Box::pin(async move {
                    let body = m.get("body").await?;
                    Ok(is_html_empty(body.as_str()))
                })
            })
            .await
            .map(Ret::Records)
    }
}

odoo_orm::method! {
    /// `_get_empty_domain(self)` (mail_message.py:1518): Return a domain
    /// matching messages considered empty. Python returns a `Domain`; the
    /// port returns its legacy list form.
    pub(crate) async fn _get_empty_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let domain = get_empty_domain_impl(recs).await?;
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

/// `_get_empty_domain(self)` (mail_message.py:1518).
async fn get_empty_domain_impl(_recs: &Records) -> OdooResult<Domain> {
    Ok(Domain::condition("attachment_ids", "=", CondValue::from_value(false))
        .and_(
            Domain::condition("body", "in", CondValue::from_value(v!([false, ""])))
                .or_(Domain::condition(
                    "body",
                    "=like",
                    CondValue::from_value(r#"<span class="o-mail-Message-edited"%></span>"#),
                )),
        )
        .and_(Domain::condition("ended_poll_ids", "=", CondValue::from_value(false)))
        .and_(Domain::condition("started_poll_ids", "=", CondValue::from_value(false)))
        .and_(Domain::condition("subtype_id.description", "=", CondValue::from_value(false))))
}

odoo_orm::method! {
    /// `_get_reply_to(self, values)` — `@api.model` (mail_message.py:1532):
    /// Return a specific reply_to for the document.
    pub(crate) async fn _get_reply_to(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Object = p.get("values", Object::new())?;
        p.done()?;
        let reply_to = get_reply_to_impl(recs, &values).await?;
        Ok(Ret::Value(reply_to))
    }
}

/// `_get_reply_to(self, values)` (mail_message.py:1532).
pub(crate) async fn get_reply_to_impl(recs: &Records, values: &Object) -> OdooResult<Value> {
    // Python evaluates the `default_get([...])` arguments eagerly, before
    // `values.get(key, default)` runs.
    let author_default = default_get_value(recs, "author_id").await?;
    let model_default = default_get_value(recs, "model").await?;
    let res_id_default = default_get_value(recs, "res_id").await?;
    let author_id = values.get("author_id").cloned().unwrap_or(author_default);
    let model = values.get("model").cloned().unwrap_or(model_default);
    let res_id = values.get("res_id").cloned().unwrap_or(res_id_default);
    let email_from = values.get("email_from").cloned().unwrap_or(null);
    let records = if model.is_truthy() && res_id.is_truthy() {
        let thread = recs.env().model(model.as_str().unwrap_or_default()).browse(ids_of_res_id(&res_id));
        // Python: `self.browse()._is_thread_message(thread=self.env[model].browse(res_id))`
        if is_thread_message_impl(&recs.browse(()), Some(&thread)).await? {
            thread
        } else {
            recs.env().model(model.as_str().unwrap_or_default())
        }
    } else if model.is_truthy() {
        recs.env().model(model.as_str().unwrap_or_default())
    } else {
        recs.env().model("mail.thread")
    };
    // `records.sudo()._notify_get_reply_to(default=email_from, author_id=author_id)[res_id or False]`
    let mut call_kwargs = Object::new();
    call_kwargs.insert("default".to_string(), email_from);
    call_kwargs.insert("author_id".to_string(), author_id);
    let ret = records.sudo(true).call("_notify_get_reply_to", &[], &call_kwargs).await?;
    let replies = match ret {
        Ret::Value(value) => value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("_notify_get_reply_to did not return a dict"))?,
        _ => return Err(OdooError::internal("_notify_get_reply_to did not return a dict")),
    };
    // `res_id or False` — the dict keys are the res_id integers and `False`
    // (the port's `Object` keys are strings: the int keys as their decimal
    // form, `False` as "false").
    let key = if res_id.is_truthy() {
        res_id.as_i64().unwrap_or_default().to_string()
    } else {
        "false".to_string()
    };
    Ok(replies.get(&key).cloned().unwrap_or(Value::Bool(false)))
}

odoo_orm::method! {
    /// `_get_message_id(self, values)` — `@api.model` (mail_message.py:1546).
    pub(crate) async fn _get_message_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Object = p.get("values", Object::new())?;
        p.done()?;
        let message_id = get_message_id_impl(recs, &values).await?;
        Ok(Ret::Value(Value::from(message_id)))
    }
}

/// `_get_message_id(self, values)` (mail_message.py:1546).
pub(crate) async fn get_message_id_impl(recs: &Records, values: &Object) -> OdooResult<String> {
    let model_default = default_get_value(recs, "model").await?;
    let res_id_default = default_get_value(recs, "res_id").await?;
    let model = values.get("model").cloned().unwrap_or(model_default);
    let res_id = values.get("res_id").cloned().unwrap_or(res_id_default);
    // Python: `values.get('reply_to_force_new', False) is True`
    let reply_to_force_new = matches!(values.get("reply_to_force_new"), Some(Value::Bool(true)));
    if reply_to_force_new {
        Ok(generate_tracking_message_id("reply_to"))
    } else if model.is_truthy()
        && res_id.is_truthy()
        && is_thread_message_impl(
            &recs.browse(()),
            Some(&recs.env().model(model.as_str().unwrap_or_default()).browse(ids_of_res_id(&res_id))),
        )
        .await?
    {
        // Python: `'%(res_id)s-%(model)s' % values` — a missing key is a
        // KeyError in Python
        let res_id_str = values
            .get("res_id")
            .ok_or_else(|| OdooError::internal("KeyError: 'res_id'"))?
            .to_string();
        let model_str = values
            .get("model")
            .and_then(Value::as_str)
            .ok_or_else(|| OdooError::internal("KeyError: 'model'"))?
            .to_string();
        Ok(generate_tracking_message_id(format!("{res_id_str}-{model_str}")))
    } else {
        Ok(generate_tracking_message_id("private"))
    }
}

odoo_orm::method! {
    /// `_is_thread_message(self, thread=None)` (mail_message.py:1557): Tool
    /// method to compute thread validity in notification methods.
    /// Thread message has a model and a res_id.
    ///
    /// The `thread` recordset travels through the dynamic call as its ids;
    /// the port reads the model from the `thread_model` keyword next to it
    /// (the calling convention carries ids only).
    pub(crate) async fn _is_thread_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let thread_ids: Option<Value> = p.opt("thread")?;
        let thread_model: Option<String> = p.opt("thread_model")?;
        p.done()?;
        let thread = match (&thread_ids, &thread_model) {
            (Some(ids), Some(model)) if ids.is_truthy() => Some(recs.env().model(model).browse(super::ids_of_value(ids))),
            (Some(ids), None) if ids.is_truthy() => {
                return Err(OdooError::internal(
                    "_is_thread_message: the thread_model keyword is required next to thread (the port's dynamic calls carry ids)",
                ))
            }
            _ => None,
        };
        Ok(Ret::Value(Value::from(is_thread_message_impl(recs, thread.as_ref()).await?)))
    }
}

/// `_is_thread_message(self, thread=None)` (mail_message.py:1557).
pub(crate) async fn is_thread_message_impl(recs: &Records, thread: Option<&Records>) -> OdooResult<bool> {
    // Python: `res_model = self.model if self else (thread and thread._name)`
    //         `res_id = self.res_id if self else (thread and thread.ids and thread.ids[0])`
    let (res_model, res_id) = if !recs.is_empty() {
        (recs.get("model").await?, recs.get("res_id").await?)
    } else {
        match thread {
            Some(thread) => {
                let model = thread.model_name().to_string();
                let id = thread.ids().first().map(Id::to_value).unwrap_or(Value::Bool(false));
                (Value::from(model), id)
            }
            None => (Value::Bool(false), Value::Bool(false)),
        }
    };
    // Python: `return bool(res_id) if (res_model and res_model != 'mail.thread') else False`
    Ok(if res_model.is_truthy() && res_model.to_string() != "mail.thread" {
        res_id.is_truthy()
    } else {
        false
    })
}

odoo_orm::method! {
    /// `_invalidate_documents(self, model=None, res_id=None)` (mail_message.py:1564):
    /// Invalidate the cache of the documents followed by ``self``.
    pub(crate) async fn _invalidate_documents(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: Option<String> = p.opt("model")?;
        let res_id: Option<Value> = p.opt("res_id")?;
        p.done()?;
        invalidate_documents_impl(recs, model.as_deref(), res_id.as_ref()).await?;
        Ok(Ret::None)
    }
}

/// `_invalidate_documents(self, model=None, res_id=None)` (mail_message.py:1564).
pub(crate) async fn invalidate_documents_impl(
    recs: &Records,
    model: Option<&str>,
    res_id: Option<&Value>,
) -> OdooResult<()> {
    let fnames = ["message_ids", "message_needaction", "message_needaction_counter"];
    recs.flush_recordset(Some(&["model", "res_id"])).await?;
    // collect documents before invalidating: invalidating 'message_ids' also
    // drops its inverse 'mail.message.res_id' from cache, for all messages
    // (mail_message.py:1568-1570)
    let mut res_ids_by_model: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
    if let (Some(model), Some(res_id)) = (model, res_id) {
        // Python: `if model and res_id:` — a non-empty model name and a
        // truthy res_id
        if !model.is_empty() && res_id.is_truthy() {
            res_ids_by_model
                .entry(model.to_string())
                .or_default()
                .insert(res_id.as_i64().unwrap_or_default());
        }
    }
    for message in recs.iter() {
        let model = message.get("model").await?;
        let res_id = message.get("res_id").await?;
        if model.is_truthy() && res_id.is_truthy() {
            res_ids_by_model
                .entry(model.to_string())
                .or_default()
                .insert(res_id.as_i64().unwrap_or_default());
        }
    }
    // Python: `issubclass(self.pool[model_name], self.pool['mail.thread'])` —
    // the descendants of `mail.thread` by `_inherit`
    let thread_descendants = descendants_of(recs.env().registry(), &["mail.thread".to_string()], &["_inherit"])?;
    for (model_name, res_ids) in res_ids_by_model {
        if !recs.env().contains_model(&model_name) || !thread_descendants.iter().any(|name| name == &model_name) {
            continue;
        }
        let ids: Vec<Id> = res_ids.into_iter().map(Id::Db).collect();
        recs.env().model(&model_name).browse(ids).invalidate_recordset(Some(&fnames), true).await?;
    }
    Ok(())
}

/// `values.get(key)` of the `_get_reply_to` / `_get_message_id` Python code:
/// `self.default_get([key]).get(key)` — the port calls the registered
/// `default_get` through the method chain (a later unit may override it).
async fn default_get_value(recs: &Records, key: &str) -> OdooResult<Value> {
    let ret = recs.call("default_get", &[v!([key])], &Object::new()).await?;
    match ret {
        Ret::Value(value) => Ok(value.get(key).cloned().unwrap_or(Value::Bool(false))),
        _ => Err(OdooError::internal("default_get did not return a dict")),
    }
}

/// `self.env[model].browse(res_id)` — the res_id value as ids (a falsy
/// res_id browses nothing).
fn ids_of_res_id(res_id: &Value) -> Vec<Id> {
    super::ids_of_value(res_id)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::model_class::ModelClass;
    use odoo_orm::model_class::ModelMeta;
    use odoo_orm::registry::Registry;

    use super::*;

    /// A registry with a bare `mail.message` class (the base method chains
    /// installed, like the registry composition does, so `set` can run).
    fn test_env() -> Environment {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = ModelClass::new("mail.message", ModelMeta::new("mail.message"));
        class.fields.insert("id".to_string(), FieldDef::id());
        class.fields.insert("model".to_string(), FieldDef::char("model"));
        class.fields.insert("res_id".to_string(), FieldDef::many2one_reference("res_id"));
        let mut chains: std::collections::HashMap<String, Vec<odoo_orm::method::Method>> = std::collections::HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(odoo_orm::model_class::MethodChain::from_methods(methods)));
        }
        registry.models.insert("mail.message".to_string(), Arc::new(class));
        // a `crm.lead` class for the thread case of `_is_thread_message`
        let mut class = ModelClass::new("crm.lead", ModelMeta::new("crm.lead"));
        class.fields.insert("id".to_string(), FieldDef::id());
        registry.models.insert("crm.lead".to_string(), Arc::new(class));
        Environment::null_cursor(Arc::new(registry))
    }

    #[tokio::test]
    async fn test_is_thread_message() {
        let env = test_env();
        let recs = env.model("mail.message").browse(vec![Id::Db(1)]);
        // on a recordset: the model and res_id fields decide (the values go
        // through the cache, `update_cache(values, validate=false)`, so the
        // fixture stays free of flush/write bookkeeping)
        recs.update_cache(vals! {"model": "crm.lead", "res_id": 42}, false).await.unwrap();
        assert!(is_thread_message_impl(&recs, None).await.unwrap());
        recs.update_cache(vals! {"res_id": false}, false).await.unwrap();
        assert!(!is_thread_message_impl(&recs, None).await.unwrap());
        recs.update_cache(vals! {"model": "mail.thread", "res_id": 42}, false).await.unwrap();
        // `res_model != 'mail.thread'` — never a thread message
        assert!(!is_thread_message_impl(&recs, None).await.unwrap());
        // on an empty recordset with a thread: the thread decides
        let crm = env.model("crm.lead").browse(vec![Id::Db(7)]);
        assert!(is_thread_message_impl(&recs.browse(()), Some(&crm)).await.unwrap());
        // a missing model on an empty self is not a thread message
        assert!(!is_thread_message_impl(&recs.browse(()), None).await.unwrap());
    }

    #[test]
    fn test_get_message_id_shapes() {
        // the three message-id shapes of the Python method, through the
        // message-id generator of odoo.tools.mail:
        // `<{random}.{now}-openerp-{res_id}@{hostname}>`
        assert!(generate_tracking_message_id("reply_to").starts_with('<'));
        assert!(generate_tracking_message_id("reply_to").contains("-openerp-reply_to@"));
        assert!(generate_tracking_message_id("42-crm.lead").contains("-openerp-42-crm.lead@"));
        assert!(generate_tracking_message_id("private").contains("-openerp-private@"));
    }
}
