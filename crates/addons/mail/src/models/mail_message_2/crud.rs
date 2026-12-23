//! Port of the CRUD and action methods of `mail.message`
//! (`odoo/addons/mail/models/mail_message.py`, unit mail-mdl-mail_message_2):
//! `create` (line 797), `write` (line 886), `unlink` (line 902),
//! `export_data` (line 925) and `action_open_document` (line 935).

use std::collections::{HashMap, HashSet};

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::{ContextReplace, Records};
use odoo_tools::misc::clean_context;
use regex::Regex;
use std::sync::LazyLock;

use super::{ids_value_list, records_ids_eq, ret_records, ret_value};

/// `_image_dataurl` (mail_message.py:29). Transcribed from unit
/// mail-mdl-mail_message (`mail_message.rs`), which is not visible from a
/// unit crate. INTEGRATION: use `crate::models::mail_message::IMAGE_DATAURL`.
static IMAGE_DATAURL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(data:image/[a-z]+?);base64,([a-z0-9+/\n]{3,}=*)\n*(['"])(?: data-filename="([^"]*)")?"#)
        .expect("valid _image_dataurl regex")
});

odoo_orm::method! {
    /// `create(self, vals_list)` — `@api.model_create_multi`
    /// (mail_message.py:797): default the author/email_from/reply_to/
    /// message_id, extract the embedded base64 images of the body into
    /// attachments, then check the read access of the linked attachments.
    pub(crate) async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let mut vals_list: Vec<Object> = match &vals_list_value {
            // backward compatibility: a single dict of values
            Value::Object(_) => vec![Object::from_value(&vals_list_value)?],
            items => items
                .as_slice()
                .ok_or_else(|| OdooError::internal("create() expects a list of dicts"))?
                .iter()
                .map(Object::from_value)
                .collect::<OdooResult<Vec<_>>>()?,
        };
        // Python rebinds `self` for the non-internal users (the context loses
        // the author/email_from defaults); the port keeps the current
        // recordset in a local binding.
        let mut current = recs.clone();
        for values in &mut vals_list {
            if !(current.env().su()
                || ret_value(
                    current.env().user().call("has_group", &[v!("base.group_user")], &Object::new()).await?,
                    "res.users.has_group",
                )?
                .is_truthy())
            {
                values.shift_remove("author_id");
                values.shift_remove("email_from");
                // Python: `self = self.with_context({k: v for k, v in
                //             self.env.context.items() if k not in
                //             ['default_author_id', 'default_email_from']})`
                let mut context = Object::new();
                for (key, value) in current.env().context() {
                    if key != "default_author_id" && key != "default_email_from" {
                        context.insert(key.clone(), value.clone());
                    }
                }
                current = current.with_context(ContextReplace(context));
            }
            if !values.contains_key("email_from") {
                // needed to compute reply_to (mail_message.py:803)
                let ret = current
                    .model("mail.thread")
                    .call(
                        "_message_compute_author",
                        &[values.get("author_id").cloned().unwrap_or(null), null],
                        &Object::new(),
                    )
                    .await?;
                let parts = ret_value(ret, "_message_compute_author")?
                    .as_slice()
                    .map(<[Value]>::to_vec)
                    .ok_or_else(|| OdooError::internal("_message_compute_author did not return a pair"))?;
                values.insert("email_from".to_string(), parts.get(1).cloned().unwrap_or(null));
            }
            if !values.get("message_id").is_some_and(Value::is_truthy) {
                let message_id = ret_value(
                    current.call("_get_message_id", &[Value::Object(values.clone())], &Object::new()).await?,
                    "_get_message_id",
                )?;
                values.insert("message_id".to_string(), message_id);
            }
            if !values.contains_key("reply_to") {
                let reply_to = ret_value(
                    current.call("_get_reply_to", &[Value::Object(values.clone())], &Object::new()).await?,
                    "_get_reply_to",
                )?;
                values.insert("reply_to".to_string(), reply_to);
            }
            // Python: `if not values.get('attachment_ids', True):
            //              del values['attachment_ids']`
            if !values.get("attachment_ids").is_some_and(Value::is_truthy) {
                if values.contains_key("attachment_ids") {
                    values.shift_remove("attachment_ids");
                }
            }
            // extract base64 images (mail_message.py:814-840)
            if let Some(body) = values.get("body").cloned() {
                let attachments = current
                    .model("ir.attachment")
                    .with_context(ContextReplace(clean_context(current.env().context())));
                let body_str = body.as_str().unwrap_or_default().to_string();
                // `data_to_url = {key: [url, name, attachment_id]}`
                let mut data_to_url: HashMap<String, (String, String, i64)> = HashMap::new();
                let mut new_body = String::with_capacity(body_str.len());
                let mut last = 0;
                for caps in IMAGE_DATAURL.captures_iter(&body_str) {
                    let matched = caps.get(0).expect("the whole match");
                    new_body.push_str(&body_str[last..matched.start()]);
                    last = matched.end();
                    // the `base64_to_boundary` callback (mail_message.py:818-839)
                    let key = caps[2].to_string();
                    let entry = match data_to_url.get(&key) {
                        Some(entry) => entry.clone(),
                        None => {
                            let name = caps
                                .get(4)
                                .filter(|filename| !filename.as_str().is_empty())
                                .map(|filename| filename.as_str().to_string())
                                .unwrap_or_else(|| format!("image{}", data_to_url.len()));
                            // Python: `Attachments.create({... 'raw': match.group(2) ...})`
                            // decodes the raw base64 during the create and a
                            // malformed payload raises `binascii.Error`, caught
                            // below. The port probes the payload with the same
                            // decode the create runs
                            // (`fields_binary::base64_decode`); the line breaks
                            // the `_image_dataurl` pattern allows in the
                            // payload are ignored, like Python's
                            // `base64.b64decode` (validate=False).
                            if odoo_orm::fields_binary::base64_decode(&key.replace('\n', "")).is_err() {
                                // Python: `except binascii_error:`
                                odoo::logging::Logger::new(super::search::LOGGER_NAME).warning(
                                    "Impossible to create an attachment out of badly formated base64 embedded image. Image has been removed.",
                                );
                                // `return match.group(3)` — the url ending
                                // quote the regexp matched (mail_message.py:831)
                                new_body.push_str(&caps[3].to_string());
                                continue;
                            }
                            let mut create_vals = Object::new();
                            create_vals.insert("name".to_string(), Value::from(name.clone()));
                            create_vals.insert("raw".to_string(), Value::from(key.clone()));
                            create_vals.insert(
                                "res_model".to_string(),
                                values.get("model").cloned().unwrap_or(null),
                            );
                            create_vals.insert("res_id".to_string(), values.get("res_id").cloned().unwrap_or(null));
                            // the remaining errors of the create (access rights,
                            // ...) propagate, like the Python `try` around it
                            let attachment = ret_records(
                                attachments.call("create", &[Value::Object(create_vals)], &Object::new()).await?,
                                "ir.attachment.create",
                            )?;
                            attachment.call("generate_access_token", &[], &Object::new()).await?;
                            let attachment_id = attachment.id()?.as_i64().unwrap_or_default();
                            // Python: `attachments = values.setdefault('attachment_ids', [])
                            //          attachments.append((4, attachment.id))`
                            let attachment_ids = values
                                .entry("attachment_ids".to_string())
                                .or_insert_with(|| v!([]));
                            match attachment_ids {
                                Value::Array(items) => items.push(v!([4, attachment_id])),
                                // Python: `values.setdefault('attachment_ids', [])` —
                                // a falsy explicit value becomes the new list
                                Value::Bool(false) | Value::Null => {
                                    *attachment_ids = Value::from_vec(vec![v!([4, attachment_id])]);
                                }
                                _ => return Err(OdooError::internal("attachment_ids must be a list of commands")),
                            }
                            let access_token = attachment.get("access_token").await?.to_string();
                            let entry = (
                                format!("/web/image/{attachment_id}?access_token={access_token}"),
                                name,
                                attachment_id,
                            );
                            data_to_url.insert(key, entry.clone());
                            entry
                        }
                    };
                    // data-attachment-id helps identify image attachments that are already inserted in the body
                    // this is notably used to avoid displaying them twice in the chatter
                    // (mail_message.py:837-838)
                    new_body.push_str(&format!(
                        "{}{} alt=\"{}\" data-attachment-id=\"{}\"",
                        entry.0,
                        caps[3].to_string(),
                        entry.1,
                        entry.2,
                    ));
                }
                new_body.push_str(&body_str[last..]);
                values.insert("body".to_string(), Value::from(new_body));
            }
        }

        // Python: `messages = super().create(vals_list)`
        let messages = ret_records(
            cx.call_super(
                recs,
                &[Value::from_vec(vals_list.iter().map(|values| Value::Object(values.clone())))],
                kwargs,
            )
            .await?,
            "super().create()",
        )?;

        // link back attachments to records, to filter out attachments linked to
        // the same records as the message (considered as ok if message is ok)
        // and check rights on other documents (mail_message.py:844-880)
        let mut attachments_tocheck = messages.env().model("ir.attachment");
        let mut doc_to_attachment_ids: HashMap<(String, String), HashSet<i64>> = HashMap::new();
        // `if all(isinstance(command, int) or command[0] in (4, 6) for values
        //          in vals_list for command in values.get('attachment_ids', ())):`
        let all_known_commands = vals_list.iter().all(|values| {
            values
                .get("attachment_ids")
                .and_then(Value::as_slice)
                .unwrap_or_default()
                .iter()
                .all(|command| match command {
                    Value::Int(_) => true,
                    parts => parts
                        .as_slice()
                        .and_then(|parts| parts.first())
                        .and_then(Value::as_i64)
                        .is_some_and(|code| code == Command::Link.code() || code == Command::Set.code()),
                })
        });
        if all_known_commands {
            let mut attachment_ids_all: HashSet<i64> = HashSet::new();
            for values in &vals_list {
                let mut message_attachment_ids: HashSet<i64> = HashSet::new();
                for command in values.get("attachment_ids").and_then(Value::as_slice).unwrap_or_default() {
                    match command {
                        Value::Int(id) => {
                            message_attachment_ids.insert(*id);
                        }
                        parts => {
                            let items = parts.as_slice().unwrap_or_default();
                            let code = items.first().and_then(Value::as_i64).unwrap_or_default();
                            if code == Command::Set.code() {
                                // `message_attachment_ids |= set(command[2])`
                                if let Some(ids) = items.get(2).and_then(Value::as_slice) {
                                    message_attachment_ids.extend(ids.iter().filter_map(Value::as_i64));
                                }
                            } else {
                                // command[0] == 4
                                if let Some(id) = items.get(1).and_then(Value::as_i64) {
                                    message_attachment_ids.insert(id);
                                }
                            }
                        }
                    }
                }
                if !message_attachment_ids.is_empty() {
                    let key = (
                        values.get("model").map(Value::to_string).unwrap_or_default(),
                        values.get("res_id").map(Value::to_string).unwrap_or_default(),
                    );
                    doc_to_attachment_ids.entry(key).or_default().extend(message_attachment_ids.iter().copied());
                    attachment_ids_all.extend(message_attachment_ids);
                }
            }
            let prefetch_ids: Vec<Id> = attachment_ids_all.iter().copied().map(Id::Db).collect();
            let attachment_sudo = messages
                .env()
                .model("ir.attachment")
                .sudo(true)
                .with_prefetch(Some(&prefetch_ids));
            for ((model, res_id), doc_attachment_ids) in &doc_to_attachment_ids {
                // check only attachments belonging to another model, access already
                // checked on message for other attachments (mail_message.py:872-876)
                let ids: Vec<Id> = doc_attachment_ids.iter().copied().map(Id::Db).collect();
                let others = attachment_sudo
                    .browse(ids)
                    .filtered(|att| {
                        let model = model.clone();
                        let res_id = res_id.clone();
                        Box::pin(async move {
                            Ok(att.get("res_model").await?.to_string() != model
                                || !att.get("res_id").await?.py_eq(&Value::from(res_id.as_str())))
                        })
                    })
                    .await?
                    .sudo(false);
                attachments_tocheck = attachments_tocheck.concat_one(&others)?;
            }
        } else {
            // fallback on read if any unknown command (mail_message.py:878)
            attachments_tocheck = messages.mapped_recs("attachment_ids").await?;
        }
        if !attachments_tocheck.is_empty() {
            attachments_tocheck.check_access("read").await?;
        }

        let to_invalidate = messages
            .filtered(|msg| {
                Box::pin(async move {
                    // `msg._is_thread_message() and msg.message_type != 'user_notification'`
                    let is_thread_message = ret_value(
                        msg.call("_is_thread_message", &[], &Object::new()).await?,
                        "_is_thread_message",
                    )?
                    .is_truthy();
                    Ok(is_thread_message && msg.get("message_type").await?.to_string() != "user_notification")
                })
            })
            .await?;
        to_invalidate.call("_invalidate_documents", &[], &Object::new()).await?;

        Ok(Ret::Records(messages))
    }
}

odoo_orm::method! {
    /// `write(self, vals)` (mail_message.py:886).
    pub(crate) async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        if !(recs.env().su()
            || ret_value(
                recs.env().user().call("has_group", &[v!("base.group_user")], &Object::new()).await?,
                "res.users.has_group",
            )?
            .is_truthy())
        {
            vals.shift_remove("author_id");
            vals.shift_remove("email_from");
        }
        // Python: `record_changed = {'message_type', 'model', 'res_id'} & vals.keys()`
        let record_changed = ["message_type", "model", "res_id"].iter().any(|fname| vals.contains_key(*fname));
        if record_changed && !recs.env().is_system().await? {
            return Err(OdooError::access(
                "Only administrators can modify 'model', 'res_id' and 'message_type' fields.",
            ));
        }
        if record_changed {
            recs.call("_invalidate_documents", &[], &Object::new()).await?;
        }
        let res = cx.call_super(recs, &[Value::Object(vals.clone())], kwargs).await?;
        if vals.get("attachment_ids").is_some_and(Value::is_truthy) {
            recs.mapped_recs("attachment_ids").await?.check_access("read").await?;
        }
        if vals.contains_key("notification_ids") || record_changed {
            recs.call("_invalidate_documents", &[], &Object::new()).await?;
        }
        Ok(res)
    }
}

odoo_orm::method! {
    /// `unlink(self)` (mail_message.py:902): cascade-delete attachments that
    /// are directly attached to the message (should only happen
    /// for mail.messages that act as parent for a standalone mail.mail record),
    /// then notify the front-end of the deletion for the partners having a user.
    pub(crate) async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // the cache of the related document doesn't need to be invalidate (see @_invalidate_documents)
        // because the unlink method invalidates the whole cache anyway
        // (mail_message.py:903-906)
        if recs.is_empty() {
            return Ok(Ret::Value(v!(true)));
        }
        recs.check_access("unlink").await?;
        let db_ids: HashSet<i64> = recs.int_ids()?.into_iter().collect();
        recs.mapped_recs("attachment_ids")
            .await?
            .filtered(|attach| {
                // the ids are cloned per record so the closure stays `Fn`
                let db_ids = db_ids.clone();
                let model_name = recs.model_name().to_string();
                Box::pin(async move {
                    let res_model = attach.get("res_model").await?;
                    let res_id = attach.get("res_id").await?;
                    // `attach.res_model == self._name and (attach.res_id in self.ids
                    //                                     or attach.res_id == 0)`
                    Ok(res_model.to_string() == model_name
                        && (res_id.as_i64().is_some_and(|id| db_ids.contains(&id)) || res_id.py_eq(&Value::Int(0))))
                })
            })
            .await?
            .unlink()
            .await?;
        // Python: `messages_by_partner = defaultdict(lambda: self.env['mail.message'])`
        // — keyed by the partner recordset, insertion order kept
        let mut messages_by_partner: Vec<(Records, Records)> = Vec::new();
        // `(self.partner_ids | self.partner_cc_ids).filtered('user_ids')`
        let partners_with_user = recs
            .recs("partner_ids")
            .await?
            .union_one(&recs.recs("partner_cc_ids").await?)?
            .filtered_field("user_ids")
            .await?;
        for elem in recs.iter() {
            let notification_authors = elem.recs("notification_ids").await?.mapped_recs("author_id").await?;
            // Python: `(elem.partner_ids | elem.partner_cc_ids) & partners_with_user
            //          | elem.notification_ids.author_id`
            let partners = elem
                .recs("partner_ids")
                .await?
                .union_one(&elem.recs("partner_cc_ids").await?)?
                .intersect(&partners_with_user)?
                .union_one(&notification_authors)?;
            for partner in partners.iter() {
                match messages_by_partner
                    .iter_mut()
                    .find(|(key, _)| records_ids_eq(key, &partner))
                {
                    Some((_, messages)) => *messages = messages.union_one(&elem.clone())?,
                    None => messages_by_partner.push((partner.clone(), elem.clone())),
                }
            }
        }
        // Notify front-end of messages deletion for partners having a user
        // (mail_message.py:921-922)
        for (partner, messages) in &messages_by_partner {
            let payload = super::object_of([("message_ids", Value::from_vec(ids_value_list(messages)?))]);
            partner
                .call("_bus_send", &[v!("mail.message/delete"), payload], &Object::new())
                .await?;
        }
        cx.call_super(recs, args, kwargs).await
    }
}

odoo_orm::method! {
    /// `export_data(self, fields_to_export)` (mail_message.py:925).
    pub(crate) async fn export_data(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields_to_export: Vec<String> = p.get("fields_to_export", Vec::new())?;
        p.done()?;
        if !recs.env().is_admin().await? {
            return Err(OdooError::access("Only administrators are allowed to export mail message"));
        }
        cx.call_super(
            recs,
            &[Value::from_vec(fields_to_export.iter().map(|field| Value::from(field.as_str())))],
            kwargs,
        )
        .await
    }
}

odoo_orm::method! {
    /// `action_open_document(self)` (mail_message.py:935): Opens the related
    /// record based on the model and ID.
    pub(crate) async fn action_open_document(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let res_id = recs.get("res_id").await?;
        let model = recs.get("model").await?;
        Ok(Ret::Value(super::object_of([
            ("res_id", res_id),
            ("res_model", model),
            ("target", Value::from("current")),
            ("type", Value::from("ir.actions.act_window")),
            ("view_mode", Value::from("form")),
        ])))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_command_codes_of_the_attachment_commands() {
        // the create() attachment command whitelist: an int, or (4, id)/(6, _, ids)
        assert_eq!(Command::Link.code(), 4);
        assert_eq!(Command::Set.code(), 6);
    }
}
