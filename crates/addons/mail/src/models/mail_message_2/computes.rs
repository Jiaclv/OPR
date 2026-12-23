//! Port of the compute/search methods of `mail.message`
//! (`odoo/addons/mail/models/mail_message.py`, unit mail-mdl-mail_message_2):
//! `default_get`, the `_compute_*` methods of lines 326-437, the
//! `res_access_*` compute/search machinery of lines 485-582 and the
//! per-field `compute=`/`search=` lambdas (lines 200-223), which the port
//! registers as per-field named methods because the field machinery resolves
//! the specs by name.

use std::collections::HashMap;

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::method::{Params, Ret};
use odoo_orm::query::Query;
use odoo_orm::records::Records;
use odoo_tools::mail::{html_to_inner_content, is_html_empty, Dom};

use super::{ids_value_list, leaf, rec_ids_value, records_ids_eq, ret_value};

/// `SHARE_DOMAIN` (mail_message.py:33): non-tracking, non-internal messages
/// with a non-internal subtype. Transcribed from unit mail-mdl-mail_message
/// (`mail_message.rs::share_domain`), which is not visible from a unit crate.
/// INTEGRATION: use `crate::models::mail_message::share_domain` instead.
pub(crate) fn share_domain() -> Domain {
    Domain::condition("message_type", "!=", CondValue::from_value("tracking"))
        .and_(Domain::condition("is_internal", "=", CondValue::from_value(false)))
        .and_(Domain::condition("subtype_id.internal", "=", CondValue::from_value(false)))
}

/// `textwrap.shorten(text, width)` (the stdlib call of `_compute_preview`,
/// mail_message.py:332): collapse the whitespace to single spaces; when the
/// result fits in ``width`` characters, return it as is; otherwise keep the
/// longest word prefix that still leaves room for `' [...]'` and append the
/// placeholder (the bare placeholder when no word fits). A width smaller
/// than the placeholder raises the `ValueError` Python raises
/// ("placeholder too large for max width").
pub(crate) fn textwrap_shorten(text: &str, width: usize) -> OdooResult<String> {
    const PLACEHOLDER: &str = "[...]";
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let char_len = |text: &str| text.chars().count();
    if char_len(PLACEHOLDER) > width {
        return Err(OdooError::internal("ValueError: placeholder too large for max width"));
    }
    if char_len(&collapsed) <= width {
        return Ok(collapsed);
    }
    let mut prefix = String::new();
    for word in collapsed.split(' ') {
        let candidate = if prefix.is_empty() { word.to_string() } else { format!("{prefix} {word}") };
        if char_len(&candidate) + 1 + char_len(PLACEHOLDER) > width {
            break;
        }
        prefix = candidate;
    }
    if prefix.is_empty() {
        Ok(PLACEHOLDER.to_string())
    } else {
        Ok(format!("{prefix} {PLACEHOLDER}"))
    }
}

/// The `data-oe-id` values of the body anchors
/// `//a[contains(@class, 'o_message_redirect') and
/// @data-oe-model='mail.message']/@data-oe-id` (mail_message.py:342-344) —
/// the XPath of the Python source, evaluated by walking the parsed body.
fn message_redirect_ids(body: &str) -> Vec<i64> {
    let dom = Dom::parse_html(body, false);
    let mut result = Vec::new();
    for anchor in dom.iter_elements_tagged(dom.root(), "a") {
        let Some(class) = dom.attr(anchor, "class") else { continue };
        if !class.split_whitespace().any(|part| part == "o_message_redirect") {
            continue;
        }
        if dom.attr(anchor, "data-oe-model") != Some("mail.message") {
            continue;
        }
        result.push(dom.attr(anchor, "data-oe-id").unwrap_or_default().to_string());
    }
    // `with contextlib.suppress(ValueError, TypeError): int(str_id)`
    result
        .into_iter()
        .filter_map(|str_id| str_id.trim().parse::<i64>().ok())
        .collect()
}

odoo_orm::method! {
    /// `default_get(self, fields)` (mail_message.py:163): default the author
    /// and the email_from through the mail.thread author computation.
    pub(crate) async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.get("fields", Vec::new())?;
        p.done()?;
        // Python: `res = super().default_get(fields)`
        let Ret::Value(res) = cx.call_super(recs, &[Value::from_vec(fields.iter().map(|field| Value::from(field.as_str())))], kwargs).await?
        else {
            return Err(OdooError::internal("super().default_get() did not return a dict"));
        };
        let mut res = res.as_object().cloned().ok_or_else(|| OdooError::internal("super().default_get() did not return a dict"))?;
        let missing_author = fields.iter().any(|field| field == "author_id") && !res.contains_key("author_id");
        let missing_email_from = fields.iter().any(|field| field == "email_from") && !res.contains_key("email_from");
        if missing_author || missing_email_from {
            // `self.env['mail.thread']._message_compute_author(res.get('author_id'), res.get('email_from'))`
            let ret = recs
                .model("mail.thread")
                .call(
                    "_message_compute_author",
                    &[res.get("author_id").cloned().unwrap_or(null), res.get("email_from").cloned().unwrap_or(null)],
                    &Object::new(),
                )
                .await?;
            let parts = ret_value(ret, "_message_compute_author")?
                .as_slice()
                .map(<[Value]>::to_vec)
                .ok_or_else(|| OdooError::internal("_message_compute_author did not return a pair"))?;
            let author_id = parts.first().cloned().unwrap_or(null);
            let email_from = parts.get(1).cloned().unwrap_or(null);
            if missing_email_from {
                res.insert("email_from".to_string(), email_from);
            }
            if missing_author {
                res.insert("author_id".to_string(), author_id);
            }
        }
        Ok(Ret::Value(Value::Object(res)))
    }
}

odoo_orm::method! {
    /// `_compute_preview` (mail_message.py:326): Returns an un-formatted
    /// version of the message body. Output is capped at 100 chars with a '
    /// [...]' suffix if applicable. It is the longest known mail client
    /// preview length (Outlook 2013).
    pub(crate) async fn _compute_preview(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for message in recs.iter() {
            let body = message.get("body").await?;
            let plaintext_ct = html_to_inner_content(body.as_str());
            // Python: `message.preview = textwrap.shorten(plaintext_ct, 190)`
            message.set("preview", textwrap_shorten(&plaintext_ct, 190)?).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_linked_message_ids` (mail_message.py:336): Compute the
    /// linked messages from the body of the message.
    pub(crate) async fn _compute_linked_message_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `{message: [linked ids]}` — keyed by the message database id (the
        // Python dict is keyed by the message recordset singleton)
        let mut message_ids_by_message: HashMap<i64, Vec<i64>> = HashMap::new();
        for message in recs.filtered_access("read").await?.iter() {
            let body = message.get("body").await?;
            if is_html_empty(body.as_str()) {
                continue;
            }
            for message_id in message_redirect_ids(body.as_str().unwrap_or_default()) {
                let id = message.id()?.as_i64().unwrap_or_default();
                message_ids_by_message.entry(id).or_default().push(message_id);
            }
        }
        let mids: Vec<i64> = message_ids_by_message.values().flatten().copied().collect();
        if mids.is_empty() {
            // Python: `self.linked_message_ids = self.env["mail.message"]`
            recs.set("linked_message_ids", v!([])).await?;
            return Ok(Ret::None);
        }
        // Remove any potential sudo from the env as linked messages are user input, returning them
        // as sudo could lead to users being able to read any arbitrary message through this feature.
        // Only allowed messages for the current user are acceptable. (mail_message.py:352-354)
        let linked_messages = recs
            .sudo(false)
            .search(
                &Value::from_vec([leaf("id", "in", Value::from_vec(mids.iter().copied().map(Value::Int)))]),
                0,
                None,
                None,
            )
            .await?;
        for message in recs.iter() {
            let linked: Vec<i64> = message
                .id()?
                .as_i64()
                .and_then(|id| message_ids_by_message.get(&id))
                .cloned()
                .unwrap_or_default();
            let kept = linked_messages
                .filtered(|m| {
                    // the linked ids are cloned per candidate so the closure
                    // stays `Fn`
                    let linked = linked.clone();
                    Box::pin(async move { Ok(m.id()?.as_i64().is_some_and(|id| linked.contains(&id))) })
                })
                .await?;
            message.set("linked_message_ids", rec_ids_value(&kept)?).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_record_name` (mail_message.py:362).
    pub(crate) async fn _compute_record_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let free = recs
            .filtered(|m| {
                Box::pin(async move {
                    let model = m.get("model").await?;
                    let res_id = m.get("res_id").await?;
                    Ok(!model.is_truthy()
                        || !res_id.is_truthy()
                        || model
                            .as_str()
                            .is_none_or(|model| !m.env().contains_model(model)))
                })
            })
            .await?;
        free.set("record_name", false).await?;
        // sudo here, as it behaves like a m2o -> can read message, can read name_get
        // (mail_message.py:365)
        for (message, record) in super::tools::record_by_message_impl(&recs.difference(&free)?).await? {
            match record.sudo(true).get("display_name").await {
                Ok(display_name) => message.set("record_name", display_name).await?,
                // Python: `except MissingError: message.record_name = False`
                Err(OdooError::MissingError(_)) => message.set("record_name", false).await?,
                Err(err) => return Err(err),
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_is_current_user_or_guest_author` (mail_message.py:374).
    pub(crate) async fn _compute_is_current_user_or_guest_author(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let user = recs.env().user();
        let is_public = ret_value(user.call("_is_public", &[], &Object::new()).await?, "res.users._is_public")?.is_truthy();
        let partner = user.recs("partner_id").await?;
        // `self.env['mail.guest']._get_guest_from_context()`
        let guest = match recs.model("mail.guest").call("_get_guest_from_context", &[], &Object::new()).await? {
            Ret::Records(guest) => guest,
            Ret::Value(value) => super::recs_of_value(&value, recs, "mail.guest"),
            Ret::None => recs.env().model("mail.guest"),
        };
        for message in recs.iter() {
            let author_id = message.recs("author_id").await?;
            let is_author = if !is_public && !author_id.is_empty() && records_ids_eq(&author_id, &partner) {
                true
            } else {
                let author_guest_id = message.recs("author_guest_id").await?;
                !author_guest_id.is_empty() && records_ids_eq(&author_guest_id, &guest)
            };
            message.set("is_current_user_or_guest_author", is_author).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_needaction` (mail_message.py:385): Need action on a
    /// mail.message = notified on my channel.
    pub(crate) async fn _compute_needaction(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let partner_id = recs.env().user().recs("partner_id").await?.id()?;
        let my_messages = recs
            .model("mail.notification")
            .sudo(true)
            .search(
                &Value::from_vec([
                    leaf("mail_message_id", "in", Value::from_vec(ids_value_list(recs)?)),
                    leaf("res_partner_id", "=", partner_id.to_value()),
                    leaf("is_read", "=", false),
                ]),
                0,
                None,
                None,
            )
            .await?
            .mapped_recs("mail_message_id")
            .await?;
        for message in recs.iter() {
            message.set("needaction", my_messages.contains(&message)?).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_search_needaction(self, operator, operand)` — `@api.model`
    /// (mail_message.py:395).
    pub(crate) async fn _search_needaction(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let _operand: Option<Value> = p.opt("operand")?;
        p.done()?;
        if operator != "in" && operator != "not in" {
            // Python: `return NotImplemented` — the domain machinery treats
            // the failure of the search method as the fallback signal
            return Err(OdooError::internal("NotImplementedError: _search_needaction"));
        }
        let is_read = operator == "not in";
        let partner_id = recs.env().user().recs("partner_id").await?.id()?;
        // `self.env['mail.notification']._search([...])` — a `Query`, carried
        // as its token through the dynamic call
        let mut call_kwargs = Object::new();
        call_kwargs.insert(
            "domain".to_string(),
            Value::from_vec([leaf("res_partner_id", "=", partner_id.to_value()), leaf("is_read", "=", is_read)]),
        );
        let notification_ids = ret_value(
            recs.model("mail.notification").call("_search", &[], &call_kwargs).await?,
            "mail.notification._search",
        )?;
        Ok(Ret::Value(Value::from_vec([leaf("notification_ids", "in", notification_ids)])))
    }
}

odoo_orm::method! {
    /// `_compute_has_error` (mail_message.py:402).
    pub(crate) async fn _compute_has_error(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let error_from_notification = recs
            .model("mail.notification")
            .sudo(true)
            .search(
                &Value::from_vec([
                    leaf("mail_message_id", "in", Value::from_vec(ids_value_list(recs)?)),
                    leaf(
                        "notification_status",
                        "in",
                        Value::from_vec([Value::from("bounce"), Value::from("exception")]),
                    ),
                ]),
                0,
                None,
                None,
            )
            .await?
            .mapped_recs("mail_message_id")
            .await?;
        for message in recs.iter() {
            message.set("has_error", error_from_notification.contains(&message)?).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_search_has_error(self, operator, operand)` (mail_message.py:409).
    pub(crate) async fn _search_has_error(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let _operand: Option<Value> = p.opt("operand")?;
        p.done()?;
        if operator != "in" {
            // Python: `return NotImplemented`
            return Err(OdooError::internal("NotImplementedError: _search_has_error"));
        }
        Ok(Ret::Value(Value::from_vec([leaf(
            "notification_ids.notification_status",
            "in",
            Value::from_vec([Value::from("bounce"), Value::from("exception")]),
        )])))
    }
}

odoo_orm::method! {
    /// `_compute_is_bookmarked` (mail_message.py:416): Compute if the message
    /// is bookmarked by the current user.
    pub(crate) async fn _compute_is_bookmarked(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let partner = recs.env().user().recs("partner_id").await?;
        let bookmarked = recs
            .sudo(true)
            .with_context(vals! {"active_test": false})
            .filtered(|msg| {
                // the partner is cloned per message so the closure stays `Fn`
                let partner = partner.clone();
                Box::pin(async move {
                    // `partner in msg.bookmarked_partner_ids and partner.active`
                    Ok(msg.recs("bookmarked_partner_ids").await?.contains(&partner)?
                        && partner.get("active").await?.is_truthy())
                })
            })
            .await?
            .sudo(false);
        for message in recs.iter() {
            message.set("is_bookmarked", bookmarked.contains(&message)?).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_search_is_bookmarked(self, operator, operand)` — `@api.model`
    /// (mail_message.py:429).
    pub(crate) async fn _search_is_bookmarked(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let _operand: Option<Value> = p.opt("operand")?;
        p.done()?;
        if operator != "in" {
            // Python: `return NotImplemented`
            return Err(OdooError::internal("NotImplementedError: _search_is_bookmarked"));
        }
        let partner_ids = ids_value_list(&recs.env().user().recs("partner_id").await?)?;
        Ok(Ret::Value(Value::from_vec([leaf(
            "bookmarked_partner_ids",
            "in",
            Value::from_vec(partner_ids),
        )])))
    }
}

odoo_orm::method! {
    /// `_compute_has_poll` (mail_message.py:435).
    pub(crate) async fn _compute_has_poll(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for message in recs.iter() {
            // Python: `message.has_poll = message.started_poll_ids or message.ended_poll_ids`
            let started = message.recs("started_poll_ids").await?;
            let ended = message.recs("ended_poll_ids").await?;
            message.set("has_poll", !started.is_empty() || !ended.is_empty()).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// The `res_access_*` machinery (mail_message.py:485-582).
// ---------------------------------------------------------------------------

/// `_compute_res_access(self, operation)` (mail_message.py:485).
pub(crate) async fn compute_res_access(recs: &Records, operation: &str) -> OdooResult<()> {
    // Python: `assert self.env.su`
    if !recs.env().su() {
        return Err(OdooError::internal("AssertionError: self.env.su"));
    }
    let field_name = format!("res_access_{operation}");
    if recs.is_empty() || !recs.browse(()).sudo(false).has_access(operation).await? {
        recs.set(&field_name, false).await?;
        return Ok(());
    }

    // Non-employee see only messages with a subtype and not internal
    // (mail_message.py:493-497): `self.sudo()._search(...)` — the override
    // dispatches through the method chain, so the call is dynamic.
    let domain = get_search_domain_share(recs)
        .await?
        .and_(Domain::condition("id", "in", CondValue::from_value(Value::from_vec(ids_value_list(recs)?))));
    let mut call_kwargs = Object::new();
    call_kwargs.insert("domain".to_string(), Value::from_vec(domain.iter_legacy()));
    let token = ret_value(recs.sudo(true).call("_search", &[], &call_kwargs).await?, "mail.message._search")?;
    let query = Query::from_token(&token)
        .ok_or_else(|| OdooError::internal("mail.message._search did not return its query as a token"))?;
    let accessible_messages = super::search::filter_accessible_from_query_impl(&recs.sudo(false), &query, operation).await?;
    accessible_messages.set(&field_name, true).await?;
    recs.difference(&accessible_messages)?.set(&field_name, false).await?;
    Ok(())
}

odoo_orm::method! {
    /// `_compute_res_access(self, operation)` (mail_message.py:485).
    pub(crate) async fn _compute_res_access(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operation: String = p.get("operation", String::new())?;
        p.done()?;
        compute_res_access(recs, &operation).await?;
        Ok(Ret::None)
    }
}

/// `MAX_COMODELS_FOR_DOMAIN` (mail_message.py:31). Transcribed from unit
/// mail-mdl-mail_message (`mail_message.rs`), which is not visible from a
/// unit crate. INTEGRATION: use `crate::models::mail_message::MAX_COMODELS_FOR_DOMAIN`.
pub(crate) const MAX_COMODELS_FOR_DOMAIN: usize = 5;

/// `_search_res_access(self, operation, domain_operator)` (mail_message.py:499).
pub(crate) async fn search_res_access(recs: &Records, operation: &str, domain_operator: &str) -> OdooResult<Domain> {
    // Python: `assert self.env.su`
    if !recs.env().su() {
        return Err(OdooError::internal("AssertionError: self.env.su"));
    }
    if domain_operator != "in" {
        // Python: `return NotImplemented`
        return Err(OdooError::internal("NotImplementedError: _search_res_access"));
    }
    let self_ = recs.sudo(false); // noqa: PLW0642
    // `domain = self.env.context.get('search_domain')` — the domain travels in
    // the context in its legacy list form
    let mut domain = match self_.env().context().get("search_domain") {
        Some(value) if value.is_truthy() => Domain::new(value)?,
        _ => Domain::true_(),
    };
    // Python: `domain.optimize_dynamic(self).map_conditions(lambda c: c if
    //             allow_sudo_search(self, c.field_expr) else Domain.TRUE)` —
    // the decisions are pre-computed per condition (the legacy leaves and the
    // conditions are the same pre-order walk); a KeyError of an unknown field
    // propagates like Python
    domain = domain.optimize_dynamic(&self_).await?;
    let mut allowed = Vec::with_capacity(domain.iter_conditions().len());
    for field_expr in super::condition_field_exprs(&domain) {
        allowed.push(super::allow_sudo_search(self_.class(), &field_expr)?);
    }
    let mut visited = 0_usize;
    domain = domain.map_conditions(&mut |cond| {
        let keep = allowed.get(visited).copied().unwrap_or(true);
        visited += 1;
        if keep {
            Domain::from(cond.clone())
        } else {
            Domain::true_()
        }
    });
    // Non-employee see only messages with a subtype and not internal
    // (mail_message.py:509-511)
    let share_domain = get_search_domain_share(&self_).await?;
    domain = share_domain.clone().and_(domain);

    // searching for all messages or a subset of models (mail_message.py:513-519)
    // Python: `res_model_names = condition_values(self, 'model', domain) or ()`
    let model_values = super::condition_values(&self_, "model", &domain).await?;
    let res_model_names: Vec<String> = model_values
        .as_ref()
        .and_then(Value::as_slice)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect::<Vec<String>>()
        })
        .unwrap_or_default();
    if operation != "read" || !(0 < res_model_names.len() && res_model_names.len() <= MAX_COMODELS_FOR_DOMAIN) {
        // Python: `query = super()._search(domain, order='id', bypass_access=True)` —
        // the super() of `_search_res_access` skips the `mail.message._search`
        // override; the dynamic call reaches it first, which returns the base
        // implementation directly (its `bypass_access` early return).
        let mut call_kwargs = Object::new();
        call_kwargs.insert("domain".to_string(), Value::from_vec(domain.iter_legacy()));
        call_kwargs.insert("order".to_string(), Value::from("id"));
        call_kwargs.insert("bypass_access".to_string(), v!(true));
        let token = ret_value(self_.call("_search", &[], &call_kwargs).await?, "_search")?;
        let query = Query::from_token(&token)
            .ok_or_else(|| OdooError::internal("_search did not return its query as a token"))?;
        // Python: `records = self.browse()._filter_accessible_from_query(query, operation)`
        let records = super::search::filter_accessible_from_query_impl(&self_.browse(()), &query, operation).await?;
        // `[('id', 'any!', query_with_ids)]` is optimized in sec_domain
        return Ok(Domain::condition("id", "any!", CondValue::Query(records._as_query(false)?)));
    }

    // search by model and res_id (mail_message.py:521-560)
    let mut model_codomains = Domain::false_(); // (model = a & res_id in ...) | (model = b & ...)
    let env = self_.with_context(vals! {"active_test": false}).env().clone();
    for res_model_name in &res_model_names {
        // Python: `if res_model_name not in env: continue`
        if !env.contains_model(res_model_name) {
            continue;
        }
        let comodel = env.model(res_model_name);
        let codomain = Domain::condition("model", "=", CondValue::from_value(comodel.model_name()));
        // `comodel_res_ids = condition_values(self, 'res_id', domain.map_conditions(
        //      lambda cond: codomain & cond if cond.field_expr == 'model' else cond))`
        let mut allowed_model_flags = Vec::with_capacity(domain.iter_conditions().len());
        for field_expr in super::condition_field_exprs(&domain) {
            allowed_model_flags.push(field_expr == "model");
        }
        let mut visited = 0_usize;
        let codomain_for_map = codomain.clone();
        let res_id_domain = domain.map_conditions(&mut |cond| {
            let is_model = allowed_model_flags.get(visited).copied().unwrap_or(false);
            visited += 1;
            if is_model {
                codomain_for_map.clone().and_(Domain::from(cond.clone()))
            } else {
                Domain::from(cond.clone())
            }
        });
        let comodel_res_ids = super::condition_values(&self_, "res_id", &res_id_domain).await?;
        // For each model, build a query with accessible comodel ids.
        // Start with a false domain and at each step:
        // 1. domain_operation is the remaining records
        // 2. update the remaining to remove currently handled records
        // 3. add to comodel_domain, the records with their access rule
        // Then: add known ids for simpler query and optimize with sudo
        // (because the rules are applied with sudo permissions) and search.
        // (mail_message.py:532-538)
        let mut comodel_domain = Domain::false_();
        let mut comodel_domain_remaining = Domain::true_();
        // `comodel._mail_get_operation_for_mail_message_operation(operation)` —
        // the (domain, operation) pairs travel as [[legacy_domain, operation], ...]
        let ret = comodel
            .call("_mail_get_operation_for_mail_message_operation", &[Value::from(operation)], &Object::new())
            .await?;
        let pairs = ret_value(ret, "_mail_get_operation_for_mail_message_operation")?;
        for pair in pairs.as_slice().unwrap_or_default() {
            let parts = pair.as_slice().unwrap_or_default();
            let domain_operation = Domain::new_internal(
                parts.first().ok_or_else(|| OdooError::internal("KeyError: 0"))?,
            )?;
            let doc_operation = parts
                .get(1)
                .and_then(Value::as_str)
                .ok_or_else(|| OdooError::internal("KeyError: 1"))?
                .to_string();
            // Python: `domain_operation, comodel_domain_remaining = (
            //              comodel_domain_remaining & domain_operation,
            //              comodel_domain_remaining & ~domain_operation)`
            let stepped = comodel_domain_remaining.clone().and_(domain_operation.clone());
            comodel_domain_remaining = comodel_domain_remaining.and_(domain_operation.not());
            let domain_operation = stepped;
            // `comodel_rule = comodel._access_domain(doc_operation)` — the
            // registered form returns the legacy list form
            let comodel_rule = match comodel.call("_access_domain", &[Value::from(doc_operation.as_str())], &Object::new()).await? {
                Ret::Value(value) => Domain::new_internal(&value)?,
                _ => return Err(OdooError::internal("_access_domain did not return a domain")),
            };
            if comodel_rule.is_false() {
                continue;
            }
            let comodel_rule = if doc_operation == "read" {
                Domain::true_() // covered by the search below
            } else {
                comodel_rule
            };
            comodel_domain = comodel_domain.or_(domain_operation.and_(comodel_rule));
        }
        if let Some(res_ids) = &comodel_res_ids {
            comodel_domain = comodel_domain.and_(Domain::condition("id", "in", CondValue::from_value(res_ids.clone())));
        }
        let comodel_domain = comodel_domain.optimize_full(&comodel.sudo(true), None).await?;
        // Python: `query = comodel._search(comodel_domain)` — the full chain of
        // the comodel (overrides included)
        let query = match comodel.call("_search", &[], &vals! {"domain": Value::from_vec(comodel_domain.iter_legacy())}).await? {
            Ret::Value(token) => Query::from_token(&token).ok_or_else(|| {
                OdooError::internal(format!("{res_model_name}._search did not return its query as a token"))
            })?,
            _ => return Err(OdooError::internal(format!("{res_model_name}._search did not return a query"))),
        };
        if query.is_empty() {
            continue;
        }
        let mut codomain = codomain;
        // Python: `if query.where_clause:` — the SQL of the where clauses is
        // non-empty (SQL truthiness is its code)
        if query.where_clause()?.is_truthy() {
            codomain = codomain.and_(Domain::condition("res_id", "any!", CondValue::Query(query)));
        }
        model_codomains = model_codomains.or_(codomain);
    }

    let partner = self_.env().user().recs("partner_id").await?;
    let partner_id = partner.id()?;
    // The search domain is only used above to restrict the models and ids
    // to check: the caller already filters on it, repeating it here would
    // only duplicate its conditions in the final query. (mail_message.py:563-565)
    Ok(share_domain.clone().and_(Domain::or_all([
        Domain::condition("author_id", "=", CondValue::from_value(partner_id.to_value())),
        Domain::condition("create_uid", "=", CondValue::from_value(self_.env().uid())),
        // force an IN condition with a list of values
        Domain::condition("partner_ids", "any!", CondValue::Query(partner._as_query(true)?)),
        Domain::condition("partner_cc_ids", "any!", CondValue::Query(partner._as_query(true)?)),
        Domain::condition("notified_partner_ids", "any!", CondValue::Query(partner._as_query(true)?)),
        // User_notification notified relevant partners, hence covered by
        // 'partner_ids' domain part (which is why it is ok to exclude them
        // complete from records-based domain). (mail_message.py:573-576)
        model_codomains.and_(Domain::condition("message_type", "!=", CondValue::from_value("user_notification"))),
    ])))
}

odoo_orm::method! {
    /// `_search_res_access(self, operation, domain_operator)` (mail_message.py:499).
    pub(crate) async fn _search_res_access(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operation: String = p.get("operation", String::new())?;
        let domain_operator: String = p.get("domain_operator", String::new())?;
        p.done()?;
        let domain = search_res_access(recs, &operation, &domain_operator).await?;
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

/// The `search=lambda self, operator, value: self._search_res_access(op, operator)`
/// of the four `res_access_*` fields (mail_message.py:199-223): the port
/// registers one named method per field (the field machinery resolves the
/// spec by name and calls it with the (operator, value) pair).
macro_rules! search_res_access_wrapper {
    ($name:ident, $operation:literal) => {
        odoo_orm::method! {
            pub(crate) async fn $name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
                -> OdooResult<Ret>
            {
                let mut p = Params::new(args, kwargs);
                let operator: String = p.get("operator", String::new())?;
                let _operand: Option<Value> = p.opt("operand")?;
                p.done()?;
                let domain = search_res_access(recs, $operation, &operator).await?;
                Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
            }
        }
    };
}

search_res_access_wrapper!(_search_res_access_read, "read");
search_res_access_wrapper!(_search_res_access_write, "write");
search_res_access_wrapper!(_search_res_access_create, "create");
search_res_access_wrapper!(_search_res_access_unlink, "unlink");

/// The `compute=lambda self: self._compute_res_access(op)` of the four
/// `res_access_*` fields (mail_message.py:199-223): one named method per
/// field, like the search side. The compute assigns the field values itself
/// (Python `self[field_name] = ...`), so the return is `None`.
macro_rules! compute_res_access_wrapper {
    ($name:ident, $operation:literal) => {
        odoo_orm::method! {
            pub(crate) async fn $name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
                -> OdooResult<Ret>
            {
                Params::new(args, kwargs).done()?;
                compute_res_access(recs, $operation).await?;
                Ok(Ret::None)
            }
        }
    };
}

compute_res_access_wrapper!(_compute_res_access_read, "read");
compute_res_access_wrapper!(_compute_res_access_write, "write");
compute_res_access_wrapper!(_compute_res_access_create, "create");
compute_res_access_wrapper!(_compute_res_access_unlink, "unlink");

/// `_get_search_domain_share(self)` (mail_message.py:579).
pub(crate) async fn get_search_domain_share(recs: &Records) -> OdooResult<Domain> {
    let is_internal = ret_value(
        recs.env().user().call("_is_internal", &[], &Object::new()).await?,
        "res.users._is_internal",
    )?
    .is_truthy();
    if is_internal {
        Ok(Domain::true_())
    } else {
        Ok(share_domain())
    }
}

odoo_orm::method! {
    /// `_get_search_domain_share(self)` (mail_message.py:579): Python returns
    /// a `Domain`; the port returns its legacy list form.
    pub(crate) async fn _get_search_domain_share(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let domain = get_search_domain_share(recs).await?;
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_textwrap_shorten_matches_the_python_call() {
        // the doctests of textwrap.shorten
        assert_eq!(textwrap_shorten("Hello  world!", 12).unwrap(), "Hello world!");
        assert_eq!(textwrap_shorten("Hello  world!", 11).unwrap(), "Hello [...]");
        // the probed behaviours of the `_compute_preview` call
        assert_eq!(textwrap_shorten("one two three four five", 15).unwrap(), "one two [...]");
        assert_eq!(textwrap_shorten("one two three four five", 13).unwrap(), "one two [...]");
        assert_eq!(textwrap_shorten("xx yy zz", 5).unwrap(), "[...]");
        assert_eq!(textwrap_shorten("aaaa bb cc", 9).unwrap(), "[...]");
        assert_eq!(textwrap_shorten("aa bb", 5).unwrap(), "aa bb");
        assert_eq!(textwrap_shorten("a  b", 60).unwrap(), "a b");
        assert_eq!(textwrap_shorten("", 10).unwrap(), "");
        // a width smaller than the placeholder: the Python ValueError
        let err = textwrap_shorten("aa bb", 4).unwrap_err();
        assert!(err.to_string().contains("placeholder too large"), "{err}");
    }

    #[test]
    fn test_message_redirect_ids_walks_the_body() {
        // the xpath of _compute_linked_message_ids, over one matching anchor
        let body = "<p>See <a href=\"#\" class=\"o_message_redirect\" data-oe-model=\"mail.message\" data-oe-id=\"42\">msg</a></p>";
        assert_eq!(message_redirect_ids(body), vec![42]);
        // several anchors, only the mail.message ones are kept
        let body = concat!(
            "<a class=\"o_message_redirect\" data-oe-model=\"mail.message\" data-oe-id=\"7\"></a>",
            "<a class=\"o_message_redirect\" data-oe-model=\"crm.lead\" data-oe-id=\"8\"></a>",
            "<a data-oe-model=\"mail.message\" data-oe-id=\"9\"></a>",
            "<a class=\"o_message_redirect other\" data-oe-model=\"mail.message\" data-oe-id=\"not-an-int\"></a>",
        );
        assert_eq!(message_redirect_ids(body), vec![7]);
        // no anchor: empty
        assert!(message_redirect_ids("<p>plain</p>").is_empty());
    }

    #[test]
    fn test_share_domain_is_the_share_domain() {
        // the local transcription matches the module constant of the Python
        // source (unit mail-mdl-mail_message carries the same definition)
        let legacy = share_domain().iter_legacy();
        assert_eq!(
            legacy,
            vec![
                v!("&"),
                v!("&"),
                v!(["message_type", "!=", "tracking"]),
                v!(["is_internal", "=", false]),
                v!(["subtype_id.internal", "=", false]),
            ]
        );
    }
}
