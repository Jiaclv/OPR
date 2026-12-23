//! Port of `odoo/addons/portal/models/mail_message.py` (unit portal-mdl-ir_http):
//! the `mail.message` extension for the frontend Chatter — the portal-aware
//! author computation and the `portal_message_format` API.
//!
//! The portal context (`portal_data`) travels through `Value` dicts, so the
//! recordsets the Python puts in it (`portal_partner`, `portal_thread`) cross
//! as ids; the thread's model name travels as the `portal_thread_model` entry
//! (a recordset cannot carry its `_name` through an id) — see the status
//! file. The same convention drives `thread` / `author_id` in the formatted
//! values: a recordset inside a dict crosses as its id (contract §14).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_orm::registry::Registry;

/// The current request, when there is one (`request and request.httprequest
/// .user_agent` of `_portal_message_format_attachments`; outside a request
/// the port reads no user agent instead of raising — see the status file).
fn safari_user_agent() -> bool {
    odoo_http::root::request_opt()
        .and_then(|request| request.httprequest().header("user-agent"))
        .map(|user_agent| odoo_tools::useragents::UserAgent::new(&user_agent).browser == Some("safari"))
        .unwrap_or(false)
}

/// `isinstance(env[model], self.pool['mail.thread'])`: whether the model of
/// the values is a `mail.thread` subclass (`self.env[model]` raises
/// `KeyError` for a falsy or unknown model, like Python).
fn extends_mail_thread_model(model: &Value, registry: &std::sync::Arc<Registry>) -> OdooResult<bool> {
    let Some(name) = model.as_str() else {
        return Err(OdooError::internal(format!("KeyError: {model}")));
    };
    if !registry.contains(name) {
        return Err(OdooError::internal(format!("KeyError: {name}")));
    }
    if name == "mail.thread" {
        return Ok(true);
    }
    let descendants = registry.descendants(&["mail.thread".to_string()], &["inherit"])?;
    Ok(descendants.iter().any(|model| model == name))
}

/// The `Value` a dynamic call returned, when it must carry one (`Ret::None`
/// reads as the falsy `False`).
fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The id of a single record as the `Value` a dict entry carries (`None` for
/// an empty recordset, like Python's `record.id`).
fn first_id(recs: &Records) -> Value {
    recs.ids().first().map(odoo_orm::identifiers::Id::to_value).unwrap_or(null)
}

/// `class MailMessage(models.Model)`, `_inherit = 'mail.message'`
/// (mail_message.py:8).
pub struct MailMessage;

impl ModelDef for MailMessage {
    fn module(&self) -> &'static str {
        "portal"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["mail.message"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_is_current_user_or_guest_author", _compute_is_current_user_or_guest_author),
            Method::new("portal_message_format", portal_message_format),
            Method::new("_portal_get_default_format_properties_names", _portal_get_default_format_properties_names),
            Method::new("_portal_message_format", _portal_message_format),
            Method::new("_portal_message_format_attachments", _portal_message_format_attachments),
        ]
    }
}

odoo_orm::method! {
    /// `_compute_is_current_user_or_guest_author(self)`
    /// (mail_message.py:11): the base computation, then the portal override:
    /// when the request context carries the portal thread and the author
    /// partner, the messages of that author on that thread count as authored
    /// by the current user.
    #[allow(non_snake_case)]
    async fn _compute_is_current_user_or_guest_author(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // super()._compute_is_current_user_or_guest_author()
        cx.call_super(recs, args, kwargs).await?;
        // portal_data = self.env.context.get("portal_data", {})
        let portal_data = recs.env().context().get("portal_data").cloned().unwrap_or_else(|| Value::Object(Object::new()));
        // portal_partner = portal_data.get("portal_partner")
        // portal_thread = portal_data.get("portal_thread")
        let portal_partner = portal_data.get("portal_partner").cloned().unwrap_or(null);
        let portal_thread = portal_data.get("portal_thread").cloned().unwrap_or(null);
        // The port convention: the thread's model travels as the
        // `portal_thread_model` entry (see the module docs).
        let portal_thread_model = portal_data.get("portal_thread_model").cloned().unwrap_or(null);
        // if (not portal_partner or not portal_thread
        //     or not isinstance(portal_partner, self.pool["res.partner"])
        //     or not isinstance(portal_thread, self.pool["mail.thread"])):
        //     return
        if !portal_partner.is_truthy() || !portal_thread.is_truthy() {
            return Ok(Ret::None);
        }
        // `isinstance(portal_partner, self.pool["res.partner"])`: the caller
        // browses res.partner; the id alone is the proof the port carries.
        // `isinstance(portal_thread, self.pool["mail.thread"])`: through the
        // ancestry of the model name the caller put in `portal_thread_model`.
        let registry = recs.env().registry().clone();
        let is_mail_thread = matches!(extends_mail_thread_model(&portal_thread_model, &registry), Ok(true));
        if !is_mail_thread {
            return Ok(Ret::None);
        }
        // for message in self:
        //     if (message.author_id == portal_partner
        //         and message.model == portal_thread._name
        //         and message.res_id == portal_thread.id):
        //         message.is_current_user_or_guest_author = True
        for message in recs.iter() {
            let author_id = message.get("author_id").await?;
            let model = message.get("model").await?;
            let res_id = message.get("res_id").await?;
            if author_id.py_eq(&portal_partner)
                && model.py_eq(&portal_thread_model)
                && res_id.py_eq(&portal_thread)
            {
                message.set("is_current_user_or_guest_author", true).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `portal_message_format(self, options=None)` (mail_message.py:31):
    /// Simpler and portal-oriented version of 'message_format'. Purpose
    /// is to prepare, organize and format values required by frontend widget
    /// (frontend Chatter).
    ///
    /// This public API asks for read access on messages before doing the
    /// actual computation in the private implementation.
    ///
    /// :param dict options: options, used notably for inheritance and adding
    ///   specific fields or properties to compute;
    ///
    /// :returns: list of dict, one per message in self. Each dict contains
    ///   values for either fields, either properties derived from fields.
    async fn portal_message_format(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let options: Option<Object> = p.opt("options")?;
        p.done()?;
        // self.check_access('read')
        recs.check_access("read").await?;
        // return self._portal_message_format(
        //     self._portal_get_default_format_properties_names(options=options),
        //     options=options,
        // )
        let properties = ret_value(
            recs.call("_portal_get_default_format_properties_names", &[], &Object::new()).await?,
            "mail.message._portal_get_default_format_properties_names",
        )?;
        let mut format_kwargs = vals! {
            "properties_names": properties,
            "options": options.clone().map(Value::Object).unwrap_or(null),
        };
        if let Some(options) = &options {
            format_kwargs.insert("options".into(), Value::Object(options.clone()));
        }
        let formatted = recs.call("_portal_message_format", &[], &format_kwargs).await?;
        Ok(Ret::Value(ret_value(formatted, "mail.message._portal_message_format")?))
    }
}

/// The properties of `_portal_get_default_format_properties_names` (the
/// Python set literal, in its written order).
const PORTAL_FORMAT_PROPERTIES: [&str; 14] = [
    "attachment_ids",
    "author_id",
    "author_guest_id",
    "body",
    "date",
    "id",
    "is_bookmarked",
    "is_internal",
    "is_message_subtype_note",
    "message_type",
    "model",
    "published_date_str",
    "res_id",
    "subtype_id",
];

odoo_orm::method! {
    /// `_portal_get_default_format_properties_names(self, options=None)`
    /// (mail_message.py:52): Fields and values to compute for portal format.
    ///
    /// :param dict options: options, used notably for inheritance and adding
    ///   specific fields or properties to compute;
    ///
    /// :returns: fields or properties derived from fields (a Python set; the
    ///   port keeps the literal order of the set display).
    #[allow(non_snake_case)]
    async fn _portal_get_default_format_properties_names(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _options: Option<Object> = p.opt("options")?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::from_vec(
            PORTAL_FORMAT_PROPERTIES.iter().map(|name| Value::from(*name)).collect::<Vec<_>>(),
        )))
    }
}

odoo_orm::method! {
    /// `_portal_message_format(self, properties_names, options=None)`
    /// (mail_message.py:78): Format messages for portal frontend. This
    /// private implementation does not check for access that should be
    /// checked beforehand.
    ///
    /// Notes:
    ///   * when asking for attachments: ensure an access token is present then
    ///     access them (using sudo);
    ///
    /// :param set properties_names: fields or properties derived from fields
    ///   for which we are going to compute values;
    ///
    /// :returns: list of dict, one per message in self. Each dict contains
    ///   values for either fields, either properties derived from fields.
    #[allow(non_snake_case)]
    async fn _portal_message_format(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let properties_names: Vec<String> = p.get("properties_names", Vec::new())?;
        let _options: Option<Object> = p.opt("options")?;
        p.done()?;
        let mut properties = properties_names;

        // message_to_attachments = {}
        let mut message_to_attachments = Object::new();
        // if 'attachment_ids' in properties_names:
        if properties.iter().any(|name| name == "attachment_ids") {
            properties.retain(|name| name != "attachment_ids");
            // attachments_sudo = self.sudo().attachment_ids
            let attachments_sudo = recs.sudo(true).recs("attachment_ids").await?;
            // related_attachments = {
            //     att_read_values['id']: att_read_values
            //     for att_read_values in attachments_sudo.read(
            //         ["checksum", "has_thumbnail", "id", "mimetype", "name",
            //          "res_id", "res_model", "type", "url"])
            // }
            let mut related_attachments = Object::new();
            for att in attachments_sudo
                .read(
                    Some(&[
                        "checksum", "has_thumbnail", "id", "mimetype", "name", "res_id", "res_model", "type", "url",
                    ]),
                    "_classic_read",
                )
                .await?
            {
                let id = att.get("id").cloned().unwrap_or(null);
                related_attachments.insert(id.to_string(), Value::Object(att));
            }
            // message_to_attachments = {
            //     message.id: [
            //         message._portal_message_format_attachments(related_attachments[att_id])
            //         for att_id in message.attachment_ids.ids
            //     ]
            //     for message in self.sudo()
            // }
            for message in recs.sudo(true).iter() {
                let mut formatted = Vec::new();
                for att_id in message.recs("attachment_ids").await?.int_ids()? {
                    let att_values = related_attachments.get(&att_id.to_string()).cloned().ok_or_else(|| {
                        OdooError::internal(format!("KeyError: {att_id}"))
                    })?;
                    let values = message
                        .call("_portal_message_format_attachments", &[], &vals! {"attachment_values": att_values})
                        .await?;
                    formatted.push(ret_value(values, "mail.message._portal_message_format_attachments")?);
                }
                message_to_attachments.insert(first_id(&message).to_string(), Value::from_vec(formatted));
            }
        }

        // fnames = {property_name for property_name in properties_names
        //     if property_name in self._fields}
        let fnames: Vec<&str> = properties
            .iter()
            .filter(|name| recs.class().field(name).is_some())
            .map(String::as_str)
            .collect();
        // vals_list = self._read_format(fnames)
        let vals_list = recs._read_format(&fnames, "_classic_read").await?;

        // note_id = self.env['ir.model.data']._xmlid_to_res_id('mail.mt_note')
        let note_id = ret_value(
            recs.model("ir.model.data").call("_xmlid_to_res_id", &[v!("mail.mt_note")], &Object::new()).await?,
            "ir.model.data._xmlid_to_res_id",
        )?;

        let mut formatted: Vec<Value> = Vec::new();
        // for message, values in zip(self, vals_list):
        for (message, values) in recs.iter().zip(vals_list.into_iter()) {
            let mut values = values;
            // values["body"] = ["markup", values["body"]]
            let body = values.get("body").cloned().unwrap_or(null);
            values.insert("body".into(), v!([v!("markup"), body]));
            // if message_to_attachments:
            if !message_to_attachments.is_empty() {
                // values['attachment_ids'] = message_to_attachments.get(message.id, {})
                let attachments = message_to_attachments
                    .get(&first_id(&message).to_string())
                    .cloned()
                    .unwrap_or_else(|| Value::Object(Object::new()));
                values.insert("attachment_ids".into(), attachments);
            }
            // if 'is_message_subtype_note' in properties_names:
            //     values['is_message_subtype_note'] =
            //         (values.get('subtype_id') or [False, ''])[0] == note_id
            if properties.iter().any(|name| name == "is_message_subtype_note") {
                let subtype_id = values.get("subtype_id").cloned().unwrap_or(null);
                let subtype_first = if subtype_id.is_truthy() {
                    subtype_id.idx(0).cloned().unwrap_or(null)
                } else {
                    v!(false)
                };
                values.insert("is_message_subtype_note".into(), Value::from(subtype_first.py_eq(&note_id)));
            }
            // if 'published_date_str' in properties_names:
            //     values['published_date_str'] =
            //         format_datetime(self.env, values['date']) if values.get('date') else ''
            if properties.iter().any(|name| name == "published_date_str") {
                let date = values.get("date").cloned().unwrap_or(null);
                let published = if date.is_truthy() {
                    Value::from(odoo_orm::lang::format_datetime(recs, &date, None, "medium", None).await?)
                } else {
                    v!("")
                };
                values.insert("published_date_str".into(), published);
            }
            // reaction_groups = []
            let mut reaction_groups: Vec<Value> = Vec::new();
            // for content, reactions in groupby(message.sudo().reaction_ids, lambda r: r.content):
            // (odoo.tools.groupby aggregates all the elements under the same
            // key, keeping the first-occurrence order)
            let reactions = message.sudo(true).recs("reaction_ids").await?;
            let mut by_content: Vec<(String, Vec<Records>)> = Vec::new();
            for reaction in reactions.iter() {
                let content = reaction.get("content").await?;
                let content = content.to_string();
                match by_content.iter_mut().find(|(key, _)| *key == content) {
                    Some((_, group)) => group.push(reaction),
                    None => by_content.push((content, vec![reaction])),
                }
            }
            for (content, group) in by_content {
                // reactions = self.env["mail.message.reaction"].union(reactions)
                let mut reactions_recs = recs.model("mail.message.reaction").browse(());
                for reaction in group {
                    reactions_recs = reactions_recs.union_one(&reaction)?;
                }
                // "guests": [{"id": guest.id, "name": guest.name}
                //     for guest in reactions.guest_id]
                let mut guests = Vec::new();
                for guest in reactions_recs.mapped_recs("guest_id").await?.iter() {
                    guests.push(v!({"id": first_id(&guest), "name": guest.get("name").await?}));
                }
                // "partners": [
                //     # sudo: res.partner - reading partners of reaction on
                //     # accessible message is allowed
                //     {"id": partner.id, "name": partner.name}
                //     for partner in reactions.partner_id.sudo()]
                let mut partners = Vec::new();
                for partner in reactions_recs.mapped_recs("partner_id").await?.sudo(true).iter() {
                    partners.push(v!({"id": first_id(&partner), "name": partner.get("name").await?}));
                }
                reaction_groups.push(v!({
                    "content": content.as_str(),
                    "count": reactions_recs.len(),
                    "guests": Value::from_vec(guests),
                    "message": first_id(&message),
                    "partners": Value::from_vec(partners),
                }));
            }
            // "author_id": {
            //     "id": message.author_id.id,
            //     "name": message.author_id.name,
            //     "avatar_128_access_token": message.author_id._get_avatar_128_access_token(),
            // } if message.author_id else False
            let author_id = if message.get("author_id").await?.is_truthy() {
                let author = message.recs("author_id").await?;
                let avatar = ret_value(
                    author.call("_get_avatar_128_access_token", &[], &Object::new()).await?,
                    "res.partner._get_avatar_128_access_token",
                )?;
                v!({
                    "id": first_id(&author),
                    "name": author.get("name").await?,
                    "avatar_128_access_token": avatar,
                })
            } else {
                v!(false)
            };
            // "thread": {
            //     "has_mail_thread": isinstance(self.env[values["model"]], self.pool["mail.thread"]),
            //     "id": values["res_id"],
            //     "model": values["model"],
            // }
            let model = values.get("model").cloned().unwrap_or(null);
            let thread = v!({
                "has_mail_thread": extends_mail_thread_model(&model, recs.env().registry())?,
                "id": values.get("res_id").cloned().unwrap_or(null),
                "model": model.clone(),
            });
            values.insert("reactions".into(), Value::from_vec(reaction_groups));
            values.insert("author_id".into(), author_id);
            values.insert("thread".into(), thread);
            formatted.push(Value::Object(values));
        }

        // linked_messages = self.linked_message_ids - self
        let linked_messages = recs.recs("linked_message_ids").await?.difference(recs)?;
        // linked_messages_vals_list = linked_messages._read_format({"id", "model", "res_id"})
        let linked_vals = linked_messages._read_format(&["id", "model", "res_id"], "_classic_read").await?;
        // record_by_linked_message = linked_messages._record_by_message()
        let record_by_linked_message = ret_value(
            linked_messages.call("_record_by_message", &[], &Object::new()).await?,
            "mail.message._record_by_message",
        )?;
        // for message, values in zip(linked_messages, linked_messages_vals_list):
        for (message, values) in linked_messages.iter().zip(linked_vals.into_iter()) {
            let mut values = values;
            // if record := record_by_linked_message.get(message):
            let record_id = record_by_linked_message.get(&first_id(&message).to_string()).cloned();
            match record_id {
                Some(record_id) if record_id.is_truthy() => {
                    // values["thread"] = {
                    //     "id": record.id,
                    //     "model": record._name,
                    //     # sudo: mail.thread - reading display_name of accessed
                    //     # thread is acceptable
                    //     "display_name": record.sudo().display_name,
                    // }
                    let model = values.get("model").cloned().unwrap_or(null);
                    let record_model = model
                        .as_str()
                        .ok_or_else(|| OdooError::internal("the linked message model should be a string"))?
                        .to_string();
                    let record_id = record_id
                        .to_i64()
                        .ok_or_else(|| OdooError::internal("the linked record id should be an integer"))?;
                    let record = recs
                        .model(&record_model)
                        .browse(vec![odoo_orm::identifiers::Id::Db(record_id)]);
                    values.insert("thread".into(), v!({
                        "id": first_id(&record),
                        "model": record_model.as_str(),
                        // sudo: mail.thread - reading display_name of accessed
                        // thread is acceptable
                        "display_name": record.sudo(true).get("display_name").await?,
                    }));
                }
                _ => {
                    // values["thread"] = False
                    values.insert("thread".into(), v!(false));
                }
            }
            formatted.push(Value::Object(values));
        }
        // vals_list.extend(linked_messages_vals_list)
        // return vals_list
        Ok(Ret::Value(Value::from_vec(formatted)))
    }
}

odoo_orm::method! {
    /// `_portal_message_format_attachments(self, attachment_values)`
    /// (mail_message.py:176): From 'attachment_values' get an updated version
    /// formatted for frontend display.
    ///
    /// :param dict attachment_values: values coming from reading attachments
    ///   in database;
    ///
    /// :returns: updated attachment_values
    #[allow(non_snake_case)]
    async fn _portal_message_format_attachments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut attachment_values: Object = p.get("attachment_values", Object::new())?;
        p.done()?;
        // safari = request and request.httprequest.user_agent
        //     and request.httprequest.user_agent.browser == 'safari'
        let safari = safari_user_agent();
        // attachment_values['mimetype'] = (
        //     'application/octet-stream' if safari and
        //     'video' in (attachment_values["mimetype"] or "")
        //     else attachment_values["mimetype"])
        let mimetype = attachment_values.get("mimetype").cloned().unwrap_or(null);
        let mimetype = if safari && mimetype.as_str().is_some_and(|mime| mime.contains("video")) {
            Value::from("application/octet-stream")
        } else {
            mimetype
        };
        attachment_values.insert("mimetype".into(), mimetype);
        // attachment = self.env['ir.attachment'].browse(attachment_values['id'])
        let attachment_id = attachment_values
            .get("id")
            .and_then(Value::to_i64)
            .ok_or_else(|| OdooError::internal("attachment_values['id'] should be an integer"))?;
        let attachment = recs
            .model("ir.attachment")
            .browse(vec![odoo_orm::identifiers::Id::Db(attachment_id)]);
        // attachment_values["raw_access_token"] = attachment._get_raw_access_token()
        let raw_access_token = ret_value(
            attachment.call("_get_raw_access_token", &[], &Object::new()).await?,
            "ir.attachment._get_raw_access_token",
        )?;
        attachment_values.insert("raw_access_token".into(), raw_access_token);
        // attachment_values["thumbnail_access_token"] = attachment._get_thumbnail_token()
        let thumbnail_access_token = ret_value(
            attachment.call("_get_thumbnail_token", &[], &Object::new()).await?,
            "ir.attachment._get_thumbnail_token",
        )?;
        attachment_values.insert("thumbnail_access_token".into(), thumbnail_access_token);
        // if self.is_current_user_or_guest_author:
        //     attachment_values["ownership_token"] = attachment._get_ownership_token()
        if recs.get("is_current_user_or_guest_author").await?.is_truthy() {
            let ownership_token = ret_value(
                attachment.call("_get_ownership_token", &[], &Object::new()).await?,
                "ir.attachment._get_ownership_token",
            )?;
            attachment_values.insert("ownership_token".into(), ownership_token);
        }
        Ok(Ret::Value(Value::Object(attachment_values)))
    }
}

/// The classes of this file, for the unit's `defs()`.
pub fn defs() -> Vec<std::sync::Arc<dyn ModelDef>> {
    vec![std::sync::Arc::new(MailMessage)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The method registrations of the extension, in the Python file order.
    #[test]
    fn extension_shape() {
        assert_eq!(
            MailMessage.methods().iter().map(|m| m.name).collect::<Vec<_>>(),
            [
                "_compute_is_current_user_or_guest_author",
                "portal_message_format",
                "_portal_get_default_format_properties_names",
                "_portal_message_format",
                "_portal_message_format_attachments",
            ],
        );
        // none of the methods is @api.model
        assert!(MailMessage.methods().iter().all(|m| !m.flags.model));
        // the extension declares no field
        assert!(MailMessage.fields().is_empty());
    }

    /// The default portal format properties, in the literal order of the
    /// Python set display.
    #[test]
    fn default_format_properties_names() {
        assert_eq!(
            PORTAL_FORMAT_PROPERTIES,
            [
                "attachment_ids",
                "author_id",
                "author_guest_id",
                "body",
                "date",
                "id",
                "is_bookmarked",
                "is_internal",
                "is_message_subtype_note",
                "message_type",
                "model",
                "published_date_str",
                "res_id",
                "subtype_id",
            ],
        );
    }

    /// The safari detection of `_portal_message_format_attachments` reads no
    /// request outside of one (the port deviation).
    #[test]
    fn safari_detection_without_request() {
        assert!(!safari_user_agent());
    }
}
