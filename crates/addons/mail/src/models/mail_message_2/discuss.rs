//! Port of the discuss API methods of `mail.message`
//! (`odoo/addons/mail/models/mail_message.py`, unit mail-mdl-mail_message_2):
//! `mark_all_as_read` (line 951), `set_message_done` (line 975),
//! `mark_as_unread` (line 995), `_message_fetch` (line 1012),
//! `_get_tracking_values_domain` (line 1071), `_message_reaction`
//! (line 1104) and `_bus_send_reaction_group` (line 1134).

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::{html_escape_no_quotes, ids_of_value, leaf, ret_value};

/// `MESSAGE_SEARCH_FILTERS` (mail_message.py:41). Transcribed from unit
/// mail-mdl-mail_message (`mail_message.rs`), which is not visible from a
/// unit crate. INTEGRATION: use `crate::models::mail_message::MESSAGE_SEARCH_FILTERS`.
const MESSAGE_SEARCH_FILTERS: [&str; 4] = ["messages", "notes", "activities", "changes"];

odoo_orm::method! {
    /// `mark_all_as_read(self, domain=None)` — `@api.model` (mail_message.py:951):
    /// not really efficient method: it does one db request for the
    /// search, and one for each message in the result set is_read to True in the
    /// current notifications from the relation.
    pub(crate) async fn mark_all_as_read(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Option<Value> = p.opt("domain")?;
        p.done()?;
        let partner_id = recs.env().user().recs("partner_id").await?.id()?;
        let notif_domain = Value::from_vec([leaf("res_partner_id", "=", partner_id.to_value()), leaf("is_read", "=", false)]);
        if domain.as_ref().is_some_and(Value::is_truthy) {
            let messages = recs.search(domain.as_ref().unwrap(), 0, None, None).await?;
            // Python: `messages.set_message_done()`
            messages.call("set_message_done", &[], &Object::new()).await?;
            return Ok(Ret::Value(Value::from_vec(ids_value_of(&messages)?)));
        }
        let notifications = recs
            .model("mail.notification")
            .sudo(true)
            .search_fetch(&notif_domain, Some(&["mail_message_id"]), 0, None, None)
            .await?;
        notifications.write(vals! {"is_read": true}).await?;
        // Python: `self.env.user._bus_send("mail.message/mark_as_read", {...})`
        let message_ids = notifications.mapped("mail_message_id").await?;
        let needaction_inbox_counter = ret_value(
            recs.env()
                .user()
                .recs("partner_id")
                .await?
                .call("_get_needaction_count", &[], &Object::new())
                .await?,
            "res.partner._get_needaction_count",
        )?;
        recs.env()
            .user()
            .call(
                "_bus_send",
                &[
                    v!("mail.message/mark_as_read"),
                    super::object_of([
                        ("message_ids", Value::from_vec(message_ids.clone())),
                        ("needaction_inbox_counter", needaction_inbox_counter),
                    ]),
                ],
                &Object::new(),
            )
            .await?;
        Ok(Ret::Value(Value::from_vec(message_ids)))
    }
}

odoo_orm::method! {
    /// `set_message_done(self)` (mail_message.py:975): Remove the needaction
    /// from messages for the current partner.
    pub(crate) async fn set_message_done(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let partner = recs.env().user().recs("partner_id").await?;
        let partner_id = partner.id()?;
        let notifications = recs
            .model("mail.notification")
            .sudo(true)
            .search_fetch(
                &Value::from_vec([
                    leaf("mail_message_id", "in", Value::from_vec(recs.int_ids()?.into_iter().map(Value::Int))),
                    leaf("res_partner_id", "=", partner_id.to_value()),
                    leaf("is_read", "=", false),
                ]),
                Some(&["mail_message_id"]),
                0,
                None,
                None,
            )
            .await?;
        if notifications.is_empty() {
            return Ok(Ret::None);
        }
        notifications.write(vals! {"is_read": true}).await?;
        // notifies changes in messages through the bus. (mail_message.py:986)
        let message_ids = notifications.mapped("mail_message_id").await?;
        let needaction_inbox_counter = ret_value(
            partner.call("_get_needaction_count", &[], &Object::new()).await?,
            "res.partner._get_needaction_count",
        )?;
        recs.env()
            .user()
            .call(
                "_bus_send",
                &[
                    v!("mail.message/mark_as_read"),
                    super::object_of([
                        ("message_ids", Value::from_vec(message_ids)),
                        ("needaction_inbox_counter", needaction_inbox_counter),
                    ]),
                ],
                &Object::new(),
            )
            .await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `mark_as_unread(self)` (mail_message.py:995): Sets the needaction on
    /// the messages for the current partner.
    pub(crate) async fn mark_as_unread(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let partner_id = recs.env().user().recs("partner_id").await?.id()?;
        let notifications = recs
            .model("mail.notification")
            .search(
                &Value::from_vec([
                    leaf("mail_message_id", "in", Value::from_vec(recs.int_ids()?.into_iter().map(Value::Int))),
                    leaf("res_partner_id", "=", partner_id.to_value()),
                    leaf("notification_type", "=", "inbox"),
                ]),
                0,
                None,
                None,
            )
            .await?;
        if notifications.is_empty() {
            return Ok(Ret::None);
        }
        notifications.write(vals! {"is_read": false, "read_date": false}).await?;
        // Python: `Store(self.env.user, notification_type="mail.message/mark_as_unread",
        //         notification_payload={"message_ids": notifications.mail_message_id.ids})
        //         .add(notifications.mail_message_id, "_store_message_fields")`
        // — `odoo/addons/mail/tools/discuss.py::Store` has no Rust port yet.
        let message_ids = notifications.mapped("mail_message_id").await?;
        let _ = message_ids;
        todo!("TODO(port): mail_message.py:1005 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)")
    }
}

odoo_orm::method! {
    /// `_message_fetch(self, domain, *, thread=None, search_term=None,
    /// search_filter=None, before=None, after=None, around=None, limit=30)`
    /// — `@api.model` (mail_message.py:1012).
    ///
    /// The `thread` recordset travels through the dynamic call as its ids;
    /// the port reads the model from the `thread_model` keyword next to it
    /// (the calling convention carries ids only — callers pass both, the
    /// Python callers pass the record as `thread`).
    pub(crate) async fn _message_fetch(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain_value: Option<Value> = p.opt("domain")?;
        let thread_ids: Option<Value> = p.opt("thread")?;
        let thread_model: Option<String> = p.opt("thread_model")?;
        let search_term: Option<String> = p.opt("search_term")?;
        let search_filter: Option<String> = p.opt("search_filter")?;
        let before: Option<Value> = p.opt("before")?;
        let after: Option<Value> = p.opt("after")?;
        let around: Option<Value> = p.opt("around")?;
        let limit: i64 = p.get("limit", 30)?;
        p.done()?;
        let thread = match (&thread_ids, &thread_model) {
            (Some(ids), Some(model)) if ids.is_truthy() => {
                Some(recs.env().model(model).browse(ids_of_value(ids)))
            }
            (Some(ids), None) if ids.is_truthy() => {
                return Err(OdooError::internal(
                    "_message_fetch: the thread_model keyword is required next to thread (the port's dynamic calls carry ids)",
                ))
            }
            _ => None,
        };
        // Python: `domain = Domain(True if domain is None else domain)`
        let mut domain = match &domain_value {
            None => Domain::true_(),
            Some(value) => Domain::new(value)?,
        };
        if let Some(thread) = &thread {
            let thread_id = thread.id()?;
            domain = domain.and_(
                Domain::condition("res_id", "=", CondValue::from_value(thread_id.to_value()))
                    .and_(Domain::condition("model", "=", CondValue::from_value(thread.model_name())))
                    .and_(Domain::condition("message_type", "!=", CondValue::from_value("user_notification"))),
            );
        }
        let is_filtered = search_filter.as_deref().is_some_and(|filter| MESSAGE_SEARCH_FILTERS.contains(&filter));
        if is_filtered {
            // `def subtype_domain(xmlid): return Domain("subtype_id", "=",
            //              self.env["ir.model.data"]._xmlid_to_res_id(xmlid))`
            let subtype_domain = |recs: &Records, xmlid: &'static str| {
                let recs = recs.clone();
                async move {
                    let res_id = ret_value(
                        recs.model("ir.model.data").call("_xmlid_to_res_id", &[v!(xmlid)], &Object::new()).await?,
                        "ir.model.data._xmlid_to_res_id",
                    )?;
                    Ok::<Domain, OdooError>(Domain::condition("subtype_id", "=", CondValue::from_value(res_id)))
                }
            };
            match search_filter.as_deref() {
                Some("messages") => {
                    domain = domain.and_(subtype_domain(recs, "mail.mt_comment").await?.and_(
                        Domain::condition("message_type", "in", CondValue::from_value(v!(["comment", "email"]))),
                    ));
                }
                Some("notes") => {
                    domain = domain.and_(
                        subtype_domain(recs, "mail.mt_note")
                            .await?
                            .and_(Domain::condition("message_type", "=", CondValue::from_value("comment"))),
                    );
                }
                Some("activities") => {
                    domain = domain.and_(subtype_domain(recs, "mail.mt_activities").await?);
                }
                _ => {
                    // changes
                    domain = domain.and_(Domain::condition("message_type", "=", CondValue::from_value("tracking")));
                }
            }
        }
        if let Some(search_term) = &search_term {
            // we replace every space by a % to avoid hard spacing matching
            // (mail_message.py:1040)
            let term = search_term.replace(' ', "%");
            let mut attachment_domain = Domain::condition("name", "ilike", CondValue::from_value(term.clone()));
            if let Some(thread) = &thread {
                let thread_id = thread.id()?;
                attachment_domain = attachment_domain.and_(
                    Domain::condition("res_model", "=", CondValue::from_value(thread.model_name()))
                        .and_(Domain::condition("res_id", "=", CondValue::from_value(thread_id.to_value())))
                        .or_(Domain::condition("res_model", "=", CondValue::from_value("mail.message"))),
                );
            }
            let message_domain = Domain::or_all([
                // any!: access to attachment is allowed if you have access to the parent model
                Domain::condition("attachment_ids", "any!", CondValue::Domain(Box::new(attachment_domain))),
                // any!: the author is shown on every message the user can read
                Domain::condition("author_id", "any!", Domain::condition("name", "ilike", CondValue::from_value(term.clone()))),
                Domain::condition("author_guest_id", "any!", Domain::condition("name", "ilike", CondValue::from_value(term.clone()))),
                Domain::condition("body", "ilike", CondValue::from_value(html_escape_no_quotes(&term))),
                Domain::condition("subject", "ilike", CondValue::from_value(term.clone())),
                Domain::condition("subtype_id.description", "ilike", CondValue::from_value(term)),
            ]);
            domain = domain.and_(message_domain);
        }
        if let Some(around) = &around {
            let around_domain = |operator: &str, value: &Value| {
                domain.clone().and_(Domain::condition("id", operator, CondValue::from_value(value.clone())))
            };
            let messages_before = recs
                .search(
                    &Value::from_vec(around_domain("<=", around).iter_legacy()),
                    0,
                    Some(limit / 2),
                    Some("id DESC"),
                )
                .await?;
            let messages_after = recs
                .search(&Value::from_vec(around_domain(">", around).iter_legacy()), 0, Some(limit / 2), Some("id ASC"))
                .await?;
            // Python: `return {**res, "messages": (messages_after +
            //             messages_before).sorted('id', reverse=True)}`
            let messages = messages_after.concat_one(&messages_before)?.sorted(Some("id"), true).await?;
            return Ok(Ret::Value(super::object_of([("messages", rec_ids_value_of(&messages)?)])));
        }
        if let Some(before) = &before {
            if before.is_truthy() {
                domain = domain.and_(Domain::condition("id", "<", CondValue::from_value(before.clone())));
            }
        }
        if let Some(after) = &after {
            if after.is_truthy() {
                domain = domain.and_(Domain::condition("id", ">", CondValue::from_value(after.clone())));
            }
        }
        let messages = recs
            .search(
                &Value::from_vec(domain.iter_legacy()),
                0,
                Some(limit),
                Some(if after.as_ref().is_some_and(Value::is_truthy) { "id ASC" } else { "id DESC" }),
            )
            .await?;
        let messages = if after.as_ref().is_some_and(Value::is_truthy) {
            messages.sorted(Some("id"), true).await?
        } else {
            messages
        };
        // Python: `res["messages"]` carries a recordset; a `Records` cannot be
        // stored in a `Value` (contract §14), so the port returns its ids.
        Ok(Ret::Value(super::object_of([("messages", rec_ids_value_of(&messages)?)])))
    }
}

odoo_orm::method! {
    /// `_get_tracking_values_domain(self, search_term)` (mail_message.py:1071):
    /// Get the domain to search for tracking values. Python returns a
    /// `Domain`; the port returns its legacy list form.
    pub(crate) async fn _get_tracking_values_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let search_term: String = p.get("search_term", String::new())?;
        p.done()?;
        let domain = get_tracking_values_domain_impl(&search_term);
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

/// `_get_tracking_values_domain(search_term)` (mail_message.py:1071).
pub(crate) fn get_tracking_values_domain_impl(search_term: &str) -> Domain {
    // `numeric_term = None; with contextlib.suppress(ValueError, TypeError):
    //  numeric_term = float(search_term)`
    let numeric_term: Option<f64> = search_term.trim().parse::<f64>().ok();
    let mut domain = Domain::or_all(
        [
            "old_value_char",
            "new_value_char",
            "old_value_text",
            "new_value_text",
            "old_value_datetime",
            "new_value_datetime",
            "field_id.name",
            "field_id.field_description",
        ]
        .iter()
        .map(|field_name| Domain::condition(*field_name, "ilike", CondValue::from_value(search_term))),
    );
    // Python: `if numeric_term:` — 0.0 is falsy, NaN is truthy
    if numeric_term.is_some_and(|numeric| numeric != 0.0) {
        let numeric_term = numeric_term.expect("checked above");
        let epsilon = 1e-9_f64; // small epsilon to allow for floating point precision
        domain = domain.or_(Domain::or_all(
            ["old_value_float", "new_value_float"].iter().map(|field_name| {
                Domain::condition(*field_name, ">=", CondValue::from_value(numeric_term - epsilon))
                    .and_(Domain::condition(*field_name, "<=", CondValue::from_value(numeric_term + epsilon)))
            }),
        ));
        if numeric_term.fract() == 0.0 {
            domain = domain.or_(Domain::or_all(
                ["old_value_integer", "new_value_integer"].iter().map(|field_name| {
                    Domain::condition(*field_name, "=", CondValue::from_value(numeric_term as i64))
                }),
            ));
        }
    }
    domain
}

odoo_orm::method! {
    /// `_message_reaction(self, content, action, partner, guest, store=None)`
    /// (mail_message.py:1104).
    pub(crate) async fn _message_reaction(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let content: Value = p.get("content", null)?;
        let action: String = p.get("action", String::new())?;
        let partner_value: Value = p.get("partner", null)?;
        let guest_value: Value = p.get("guest", null)?;
        let store: Option<Value> = p.opt("store")?;
        p.done()?;
        recs.ensure_one()?;
        let partner_id = first_id_of(&partner_value);
        let guest_id = first_id_of(&guest_value);
        // search for existing reaction (mail_message.py:1106-1114)
        let mut domain = vec![
            leaf("message_id", "=", recs.id()?.to_value()),
            leaf("partner_id", "=", partner_id.clone()),
            leaf("guest_id", "=", guest_id.clone()),
        ];
        if content.is_truthy() {
            domain.push(leaf("content", "=", content.clone()));
        }
        let reaction = recs.model("mail.message.reaction").search(&Value::from_vec(domain), 0, Some(1), None).await?;
        let mut content = content;
        // create/unlink reaction if necessary (mail_message.py:1116-1127)
        if action == "add" && reaction.is_empty() {
            let mut create_values = Object::new();
            create_values.insert("message_id".to_string(), recs.id()?.to_value());
            create_values.insert("content".to_string(), content.clone());
            create_values.insert("partner_id".to_string(), partner_id);
            create_values.insert("guest_id".to_string(), guest_id);
            recs.model("mail.message.reaction").call("create", &[Value::Object(create_values)], &Object::new()).await?;
        }
        if action == "remove" && !reaction.is_empty() {
            content = reaction.get("content").await?;
            reaction.unlink().await?;
        }
        if store.is_some() {
            // Python: `store.add(self, "_store_reaction_group_fields",
            //             fields_params={"content": content})`
            todo!("TODO(port): mail_message.py:1130 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)")
        }
        // send the reaction group to bus for logged in users (mail_message.py:1132)
        recs.call("_bus_send_reaction_group", &[content], &Object::new()).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_bus_send_reaction_group(self, content)` (mail_message.py:1134).
    pub(crate) async fn _bus_send_reaction_group(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _content: Value = p.get("content", null)?;
        p.done()?;
        // Python: `store = Store(bus_channel=self)
        //          store.add(self, "_store_reaction_group_fields", fields_params={"content": content})`
        todo!("TODO(port): mail_message.py:1135 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)")
    }
}

/// The first database id a dynamic-call value stands for (`partner.id` of the
/// Python code; `False` for an empty recordset).
fn first_id_of(value: &Value) -> Value {
    ids_of_value(value)
        .first()
        .map(|id| id.to_value())
        .unwrap_or(Value::Bool(false))
}

/// The ids of a recordset as the `Value` a dict entry carries.
fn rec_ids_value_of(recs: &Records) -> OdooResult<Value> {
    Ok(Value::from_vec(recs.int_ids()?.into_iter().map(Value::Int)))
}

/// The ids of a recordset as a list of int `Value`s (`messages.ids`).
fn ids_value_of(recs: &Records) -> OdooResult<Vec<Value>> {
    Ok(recs.int_ids()?.into_iter().map(Value::Int).collect())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_get_tracking_values_domain_text_fields() {
        // the eight ilike leaves on the tracking value fields
        let legacy = get_tracking_values_domain_impl("hello").iter_legacy();
        assert_eq!(
            legacy,
            vec![
                v!("|"), v!("|"), v!("|"), v!("|"), v!("|"), v!("|"), v!("|"),
                v!(["old_value_char", "ilike", "hello"]),
                v!(["new_value_char", "ilike", "hello"]),
                v!(["old_value_text", "ilike", "hello"]),
                v!(["new_value_text", "ilike", "hello"]),
                v!(["old_value_datetime", "ilike", "hello"]),
                v!(["new_value_datetime", "ilike", "hello"]),
                v!(["field_id.name", "ilike", "hello"]),
                v!(["field_id.field_description", "ilike", "hello"]),
            ]
        );
    }

    #[test]
    fn test_get_tracking_values_domain_numeric_term() {
        // a numeric term adds the float range and the integer equality leaves
        let legacy = get_tracking_values_domain_impl("42").iter_legacy();
        let legacy: Vec<String> = legacy.iter().map(|value| value.py_repr()).collect();
        assert!(legacy.contains(&v!(["old_value_float", ">=", 42.0 - 1e-9]).py_repr()), "{legacy:?}");
        assert!(legacy.contains(&v!(["old_value_float", "<=", 42.0 + 1e-9]).py_repr()), "{legacy:?}");
        assert!(legacy.contains(&v!(["new_value_float", ">=", 42.0 - 1e-9]).py_repr()), "{legacy:?}");
        assert!(legacy.contains(&v!(["old_value_integer", "=", 42]).py_repr()), "{legacy:?}");
        assert!(legacy.contains(&v!(["new_value_integer", "=", 42]).py_repr()), "{legacy:?}");
        // 0.0 is falsy in Python: no numeric leaves
        let legacy = get_tracking_values_domain_impl("0.0").iter_legacy();
        assert_eq!(legacy.len(), 15, "{legacy:?}");
        // a non-integral number adds the float leaves but not the integer ones
        let legacy = get_tracking_values_domain_impl("1.5").iter_legacy();
        let legacy: Vec<String> = legacy.iter().map(|value| value.py_repr()).collect();
        assert!(legacy.contains(&v!(["old_value_float", ">=", 1.5 - 1e-9]).py_repr()), "{legacy:?}");
        assert!(!legacy.contains(&v!(["old_value_integer", "=", 1]).py_repr()), "{legacy:?}");
    }
}
