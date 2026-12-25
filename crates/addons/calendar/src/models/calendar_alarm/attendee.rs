//! Port of `odoo/addons/calendar/models/calendar_attendee.py` (unit
//! calendar-mdl-calendar_alarm): `CalendarAttendee` (`calendar.attendee`).
//!
//! The mail/template/attachment/message calls are dynamic
//! (`recs.model("mail.template").call(...)`, ...): the mail addon and the base
//! addon are above this unit. The recordsets Python passes around travel as
//! ids.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_orm::records::ContextReplace;
use odoo_tools::misc::{clean_context, split_every};

/// `class CalendarAttendee(models.Model)` (calendar_attendee.py:14):
/// Calendar Attendee Information.
pub struct CalendarAttendee;

impl CalendarAttendee {
    /// The `STATE_SELECTION` class attribute (calendar_attendee.py:24).
    pub const STATE_SELECTION: [(&'static str, &'static str); 4] = [
        ("accepted", "Yes"),
        ("declined", "No"),
        ("tentative", "Maybe"),
        ("needsAction", "Needs Action"),
    ];
}

impl ModelDef for CalendarAttendee {
    fn module(&self) -> &'static str {
        "calendar"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("calendar.attendee") // _name
            .description("Calendar Attendee Information") // _description
            .rec_name("common_name") // _rec_name
            .order("create_date ASC") // _order
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // event
            FieldDef::many2one("event_id", "calendar.event")
                .string("Meeting linked")
                .required(true)
                .index(true)
                .ondelete("cascade"),
            FieldDef::many2one("recurrence_id", "calendar.recurrence").related("event_id.recurrence_id"),
            // attendee
            FieldDef::many2one("partner_id", "res.partner")
                .string("Attendee")
                .required(true)
                .index(true)
                .readonly(true)
                .ondelete("cascade"),
            FieldDef::char("email").string("Email").related("partner_id.email"),
            FieldDef::char("phone").string("Phone").related("partner_id.phone"),
            FieldDef::char("common_name").string("Common name").compute("_compute_common_name").store(true),
            FieldDef::char("access_token")
                .string("Invitation Token")
                .default("_default_access_token")
                .groups("base.group_system"),
            // Python: `fields.Selection(_tz_get, compute='_compute_mail_tz', help=...)` —
            // `_tz_get` is the base res_partner helper; the port registers it
            // as a model method delegating dynamically
            FieldDef::selection("mail_tz", SelectionSpec::Method("_tz_get"))
                .compute("_compute_mail_tz")
                .help("Timezone used for displaying time in the mail template"),
            // state
            FieldDef::selection(
                "state",
                SelectionSpec::Static(
                    Self::STATE_SELECTION.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
                ),
            )
            .string("Status")
            .default(v!("needsAction")),
            FieldDef::selection(
                "availability",
                SelectionSpec::Static(vec![("free".into(), "Available".into()), ("busy".into(), "Busy".into())]),
            )
            .string("Available/Busy")
            .readonly(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends('partner_id', 'partner_id.name', 'email')
            Method::new("_compute_common_name", _compute_common_name)
                .depends(&["partner_id", "partner_id.name", "email"]),
            Method::new("_compute_mail_tz", _compute_mail_tz),
            Method::new("_tz_get", _tz_get),
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("unlink", unlink),
            Method::new("copy", copy),
            Method::new("_unsubscribe_partner", _unsubscribe_partner),
            // ------------------------------------------------------------
            // MAILING
            // ------------------------------------------------------------
            // @api.model
            Method::new("_mail_template_default_values", _mail_template_default_values).model(),
            Method::new("_message_add_default_recipients", _message_add_default_recipients),
            Method::new("_send_invitation_emails", _send_invitation_emails),
            Method::new("_notify_attendees", _notify_attendees),
            // ------------------------------------------------------------
            // STATE MANAGEMENT
            // ------------------------------------------------------------
            Method::new("do_tentative", do_tentative),
            Method::new("do_accept", do_accept),
            Method::new("do_decline", do_decline),
        ]
    }
}

method! {
    /// `_default_access_token(self)` (calendar_attendee.py:21): the
    /// `default` of the `access_token` field, `uuid.uuid4().hex`.
    pub async fn _default_access_token(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `return uuid.uuid4().hex` — the 32 hex digits of a v4 UUID
        // (`Uuid::new_v4().simple().to_string()`); the `uuid` crate is in the
        // addon crate's dependencies but not in this unit build yet
        todo!("TODO(port): calendar_attendee.py:22 needs the uuid crate in the unit build (uuid.uuid4().hex)")
    }
}

method! {
    /// `_compute_common_name(self)` (calendar_attendee.py:47),
    /// `@api.depends('partner_id', 'partner_id.name', 'email')`.
    pub async fn _compute_common_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for attendee in recs.iter() {
            // Python: `attendee.common_name = attendee.partner_id.name or attendee.email`
            let partner_name = attendee.recs("partner_id").await?.get("name").await?;
            let common_name = if partner_name.is_truthy() { partner_name } else { attendee.get("email").await? };
            attendee.set("common_name", common_name).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_mail_tz(self)` (calendar_attendee.py:51).
    pub async fn _compute_mail_tz(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for attendee in recs.iter() {
            // Python: `attendee.mail_tz = attendee.partner_id.tz`
            let tz = attendee.recs("partner_id").await?.get("tz").await?;
            attendee.set("mail_tz", tz).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_tz_get(self)` (calendar_attendee.py:40): the selection callable of
    /// the `mail_tz` field — the base `res.partner._tz_get` helper the Python
    /// file imports; the port resolves it dynamically on `res.partner`.
    pub async fn _tz_get(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let tzs = recs.model("res.partner").call("_tz_get", &[], &Object::new()).await?;
        Ok(tzs)
    }
}

method! {
    /// `create(self, vals_list)` (calendar_attendee.py:56),
    /// `@api.model_create_multi`.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        let mut new_vals_list = Vec::with_capacity(vals_list.len());
        for value in vals_list {
            let mut values = Object::from_value(&value)?;
            // by default, if no state is given for the attendee corresponding to the current user
            // that means he's the event organizer so we can set his state to "accepted"
            // Python: `values.get('partner_id') == self.env.user.partner_id.id`
            let user_partner_id = recs.env().user().recs("partner_id").await?.get("id").await?;
            if !values.contains_key("state") && values.get("partner_id") == Some(&user_partner_id) {
                values.insert("state".to_string(), v!("accepted"));
            }
            if !values.get("email").is_some_and(Value::is_truthy) && values.get("common_name").is_some_and(Value::is_truthy)
            {
                // Python: `common_nameval = values.get("common_name").split(':')`
                //         `email = [x for x in common_nameval if '@' in x]`
                //         `values['email'] = email[0] if email else ''`
                let common_name = values.get("common_name").and_then(Value::as_str).unwrap_or_default().to_string();
                let email = common_name.split(':').find(|part| part.contains('@')).unwrap_or("");
                values.insert("email".to_string(), Value::from(email));
                values.insert("common_name".to_string(), Value::from(common_name));
            }
            new_vals_list.push(Value::Object(values));
        }
        let attendees = match cx.call_super(recs, &[Value::from_vec(new_vals_list)], kwargs).await? {
            Ret::Records(attendees) => attendees,
            _ => return Err(OdooError::internal("calendar.attendee.create did not return a recordset")),
        };
        // Python: `attendees.event_id.check_access('write')`
        attendees.recs("event_id").await?.check_access("write").await?;
        Ok(attendees.into())
    }
}

method! {
    /// `write(self, vals)` (calendar_attendee.py:71).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let attendees = cx.call_super(recs, args, kwargs).await?;
        // Python: `self.event_id.check_access('write')`
        recs.recs("event_id").await?.check_access("write").await?;
        Ok(attendees)
    }
}

method! {
    /// `unlink(self)` (calendar_attendee.py:76).
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.call("_unsubscribe_partner", &[], &Object::new()).await?;
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `copy(self, default=None)` (calendar_attendee.py:80).
    pub async fn copy(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _default: Option<Object> = p.opt("default")?;
        p.done()?;
        let _ = recs;
        // Python: `raise UserError(_('You cannot duplicate a calendar attendee.'))`
        Err(OdooError::user("You cannot duplicate a calendar attendee."))
    }
}

method! {
    /// `_unsubscribe_partner(self)` (calendar_attendee.py:83).
    pub async fn _unsubscribe_partner(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for event in recs.recs("event_id").await?.iter() {
            // Python: `partners = (event.attendee_ids & self).partner_id & event.message_partner_ids`
            let attendee_ids = event.recs("attendee_ids").await?;
            let attendees = attendee_ids.intersect(recs)?;
            let partners = attendees.recs("partner_id").await?;
            let message_partner_ids = event.recs("message_partner_ids").await?;
            let partners = partners.intersect(&message_partner_ids)?;
            // Python: `event.message_unsubscribe(partner_ids=partners.ids)`
            let mut kwargs = Object::new();
            kwargs.insert("partner_ids".to_string(), super::rec_ids_value(&partners)?);
            event.call("message_unsubscribe", &[], &kwargs).await?;
        }
        Ok(Ret::None)
    }
}

// ------------------------------------------------------------
// MAILING
// ------------------------------------------------------------

method! {
    /// `_mail_template_default_values(self)` (calendar_attendee.py:93),
    /// `@api.model`.
    pub async fn _mail_template_default_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(vals! {
            "email_from": "{{ (object.event_id.user_id.email_formatted or user.email_formatted or '') }}",
            "email_to": false,
            "partner_to": false,
            "partner_cc": false,
            "lang": "{{ object.partner_id.lang }}",
            "use_default_to": true,
        }.into()))
    }
}

method! {
    /// `_message_add_default_recipients(self)` (calendar_attendee.py:103):
    /// override: partner_id being the only stored field, we can currently
    /// simplify computation, we have no other choice than relying on it.
    /// The port keys the result by the decimal attendee id string.
    pub async fn _message_add_default_recipients(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut result = Object::new();
        for attendee in recs.iter() {
            let id = super::db_id(&attendee.id()?)?;
            let partners = attendee.recs("partner_id").await?;
            result.insert(
                id.to_string(),
                vals! {
                    "partners": super::rec_ids_value(&partners)?,
                    "email_to_lst": v!([]),
                    "email_cc_lst": v!([]),
                }
                .into(),
            );
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_send_invitation_emails(self)` (calendar_attendee.py:114): hook to be
    /// able to override the invitation email sending process. Notably inside
    /// appointment to use a different mail template from the appointment type.
    pub async fn _send_invitation_emails(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let now = odoo_orm::fields_temporal::datetime_now();
        let to_invite = recs
            .filtered(|attendee| {
                Box::pin(async move {
                    // Python: `attendee.event_id.start > now`
                    let start = attendee.recs("event_id").await?.get("start").await?;
                    let Some(start) = start.as_datetime() else {
                        return Err(OdooError::internal(
                            "'>' not supported between instances of 'bool' and 'datetime.datetime'",
                        ));
                    };
                    Ok(start > now)
                })
            })
            .await?;
        // Python: `self.env.ref('calendar.calendar_template_meeting_invitation',
        //           raise_if_not_found=False)`
        let mail_template = recs.env().ref_("calendar.calendar_template_meeting_invitation", false).await?;
        let mail_template = super::rec_ids_value(&mail_template.unwrap_or_else(|| to_invite.browse(())))?;
        let mut kwargs = Object::new();
        kwargs.insert("mail_template".to_string(), mail_template);
        kwargs.insert("force_send".to_string(), v!(true));
        to_invite.call("_notify_attendees", &[], &kwargs).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_notify_attendees(self, mail_template, notify_author=False, force_send=False,
    /// completion_log_message=False)` (calendar_attendee.py:123): notify
    /// attendees about event main changes (invite, cancel, ...) based on
    /// template.
    ///
    /// :param mail_template: a mail.template record
    /// :param force_send: if set to True, the mail(s) will be sent immediately (instead of the next queue processing)
    /// :param completion_log_message: if set, the value is used as message body in the calendar.event log.
    pub async fn _notify_attendees(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mail_template_value: Value = p.get("mail_template", Value::Null)?;
        let notify_author: Value = p.get("notify_author", Value::Bool(false))?;
        let force_send: Value = p.get("force_send", Value::Bool(false))?;
        let completion_log_message: Value = p.get("completion_log_message", Value::Bool(false))?;
        let (_, _extra_kwargs) = p.remaining();
        p.done()?;
        let mail_template = recs.model("mail.template").browse(
            super::db_ids_of_value(&mail_template_value)
                .into_iter()
                .map(odoo_orm::identifiers::Id::Db)
                .collect::<Vec<_>>(),
        );

        let mut force_send_limit = 100_i64;
        if force_send.is_truthy() {
            force_send_limit = super::ret_value(
                recs
                    .model("ir.config_parameter")
                    .sudo(true)
                    .call("get_int", &[v!("mail.mail_force_send_limit"), v!(100)], &Object::new())
                    .await?,
                "ir.config_parameter.get_int",
            )?
            .to_i64()
            .unwrap_or(100);
        }
        let mut notified_attendees_ids: Vec<i64> = recs.ids().iter().filter_map(Id::as_i64).collect();
        // Python: `for event, attendees in self.grouped('event_id').items():`
        for (_key, (_event_id, attendees)) in recs.grouped_field("event_id").await? {
            let skip = super::ret_value(
                attendees
                    .recs("event_id")
                    .await?
                    .call("_skip_send_mail_status_update", &[], &Object::new())
                    .await?,
                "calendar.event._skip_send_mail_status_update",
            )?;
            if skip.is_truthy() {
                // Python: `notified_attendees_ids -= set(attendees.ids)`
                for id in attendees.ids().iter().filter_map(Id::as_i64) {
                    notified_attendees_ids.retain(|kept| kept != &id);
                }
            }
        }
        let notified_attendees = recs.browse(
            notified_attendees_ids.into_iter().map(odoo_orm::identifiers::Id::Db).collect::<Vec<_>>(),
        );
        if mail_template_value.as_str().is_some() {
            // Python: `raise ValueError('Template should be a template record, not an XML ID anymore.')`
            return Err(OdooError::internal(
                "Template should be a template record, not an XML ID anymore.",
            ));
        }
        let block_mail = super::ret_value(
            recs
                .model("ir.config_parameter")
                .sudo(true)
                .call("get_bool", &[v!("calendar.block_mail")], &Object::new())
                .await?,
            "ir.config_parameter.get_bool",
        )?;
        if block_mail.is_truthy() || recs.env().context().get("no_mail_to_attendees").map(Value::is_truthy).unwrap_or(false)
        {
            return Ok(Ret::Value(v!(false)));
        }
        if !mail_template_value.is_truthy() {
            // Python: `_logger.warning("No template passed to %s notification process. Skipped.", self)`
            odoo::logging::Logger::new("odoo.addons.calendar.models.calendar_attendee")
                .warning(format!("No template passed to {recs} notification process. Skipped."));
            return Ok(Ret::Value(v!(false)));
        }

        // get ics file for all meetings
        // Python: `ics_files = notified_attendees.event_id._get_ics_file()` —
        // a `{event_id: bytes}` dict; the port keeps the ids-keyed object
        let ics_files = super::ret_object(
            notified_attendees.recs("event_id").await?.call("_get_ics_file", &[], &Object::new()).await?,
            "calendar.event._get_ics_file",
        )?;

        // If the mail template has attachments, prepare copies for each attendee (to be added to each attendee's mail)
        let template_attachment_ids = mail_template.recs("attachment_ids").await?;
        let mut attendee_id_attachment_id_map: Object = Object::new();
        if !template_attachment_ids.is_empty() {
            // Setting res_model to ensure attachments are linked to the msg (otherwise only internal users are allowed link attachments)
            // Python: `[a.copy_data({'res_id': 0, 'res_model': 'mail.compose.message'})[0]
            //          for a in mail_template.attachment_ids]`
            let mut attachments_values = Vec::new();
            for attachment in template_attachment_ids.iter() {
                let copy_data = super::ret_value(
                    attachment
                        .call(
                            "copy_data",
                            &[Value::Object(vals! {"res_id": 0, "res_model": "mail.compose.message"})],
                            &Object::new(),
                        )
                        .await?,
                    "ir.attachment.copy_data",
                )?;
                let first = copy_data.as_slice().and_then(|items| items.first()).cloned().unwrap_or(Value::Null);
                attachments_values.push(Object::from_value(&first)?);
            }
            // Python: `attachments_values *= len(self)`
            let mut repeated = attachments_values.clone();
            for _ in 1..recs.len().max(1) {
                repeated.extend(attachments_values.iter().cloned());
            }
            let attachment_ids = super::ret_records(
                recs.model("ir.attachment").call("create", &[Value::from_vec(repeated.into_iter().map(Value::Object).collect::<Vec<Value>>())], &Object::new()).await?,
                "ir.attachment.create",
            )?;
            let attendee_attachment_ids: Vec<i64> = attachment_ids.ids().iter().filter_map(Id::as_i64).collect();
            // Python: `dict(zip(self.ids, split_every(template_attachment_count,
            //           attendee_attachment_ids, list)))`
            let pieces = split_every(template_attachment_ids.len(), attendee_attachment_ids);
            for (attendee, piece) in recs.ids().iter().zip(pieces) {
                if let Some(attendee_id) = attendee.as_i64() {
                    attendee_id_attachment_id_map
                        .insert(attendee_id.to_string(), Value::from_vec(piece.into_iter().map(Value::Int)));
                }
            }
        }

        // Python: `mail_messages = self.env['mail.message']`
        let mut mail_messages = recs.model("mail.message").browse(());
        let mut events_to_notify = recs.model("calendar.event").browse(());
        let user_partner_id = recs.env().user().recs("partner_id").await?.get("id").await?;
        for attendee in notified_attendees.iter() {
            let email = attendee.get("email").await?;
            // Python: `if attendee.email and (notify_author or attendee.partner_id != self.env.user.partner_id)`
            let attendee_partner_id = attendee.recs("partner_id").await?.get("id").await?;
            let is_author = attendee_partner_id.py_eq(&user_partner_id);
            if email.is_truthy() && (notify_author.is_truthy() || !is_author) {
                let event = attendee.recs("event_id").await?;
                let event_id = super::db_id(&event.id()?)?;
                let ics_file = ics_files.get(&event_id.to_string()).cloned().unwrap_or(Value::Null);

                // Add template attachments copies to the attendee's email, if available
                let attendee_attachment_ids: Vec<Value> = attendee_id_attachment_id_map
                    .get(&super::db_id(&attendee.id()?)?.to_string())
                    .and_then(Value::as_slice)
                    .map(<[Value]>::to_vec)
                    .unwrap_or_default();
                let mut attachment_ids = attendee_attachment_ids;

                if ics_file.is_truthy() {
                    // Python: `context = {**clean_context(self.env.context), 'no_document': True}`
                    let mut context = clean_context(recs.env().context());
                    context.insert("no_document".to_string(), v!(true)); // An ICS file must not create a document
                    let create_vals = vals! {
                        "raw": ics_file.clone(),
                        "description": "invitation.ics",
                        "mimetype": "text/calendar",
                        "res_id": 0,
                        "res_model": "mail.compose.message",
                        "name": "invitation.ics",
                    };
                    let created = super::ret_records(
                        recs
                            .model("ir.attachment")
                            .with_context(ContextReplace(context))
                            .call("create", &[Value::Object(create_vals)], &Object::new())
                            .await?,
                        "ir.attachment.create",
                    )?;
                    if let Some(id) = created.ids().first().and_then(Id::as_i64) {
                        attachment_ids.push(Value::Int(id));
                    }
                }

                // Python: `mail_template._render_field('body_html', attendee.ids,
                //             compute_lang=True)[attendee.id]`
                let render_field = |field: &'static str, compute_lang: bool| {
                    let mail_template = mail_template.clone();
                    let attendee = attendee.clone();
                    async move {
                        let mut kwargs = Object::new();
                        if compute_lang {
                            kwargs.insert("compute_lang".to_string(), v!(true));
                        }
                        let rendered = super::ret_value(
                            mail_template
                                .call("_render_field", &[v!(field), Value::from_vec(attendee.ids().iter().map(Id::to_value))], &kwargs)
                                .await?,
                            "mail.template._render_field",
                        )?;
                        // Python: `[attendee.id]` — the dict keyed by the id string
                        let attendee_id = super::db_id(&attendee.id()?)?.to_string();
                        rendered
                            .as_object()
                            .and_then(|object| object.get(&attendee_id).cloned())
                            .ok_or_else(|| OdooError::internal(format!(
                                "mail.template._render_field({field:?}) has no entry for the attendee"
                            )))
                    }
                };
                let body = render_field("body_html", true).await?;
                let subject = render_field("subject", true).await?;
                let email_from = render_field("email_from", false).await?;
                // Python: `attendee.event_id.with_context(no_document=True).sudo().message_notify(...)`
                let author = event.recs("user_id").await?.recs("partner_id").await?;
                let author_id = if !author.is_empty() {
                    author.get("id").await?
                } else {
                    recs.env().user().recs("partner_id").await?.get("id").await?
                };
                let notify_kwargs = vals! {
                    "email_from": if email_from.is_truthy() { email_from } else { Value::Null }, // use None to trigger fallback sender
                    "author_id": author_id,
                    "body": body,
                    "subject": subject,
                    "notify_author": notify_author.clone(),
                    "partner_ids": super::rec_ids_value(&attendee.recs("partner_id").await?)?,
                    "email_layout_xmlid": "mail.mail_notification_light",
                    "attachment_ids": Value::from_vec(attachment_ids),
                    "force_send": false,
                };
                let message = super::ret_records(
                    event
                        .with_context(vals! {"no_document": true})
                        .sudo(true)
                        .call("message_notify", &[], &notify_kwargs)
                        .await?,
                    "mail.thread.message_notify",
                )?;
                mail_messages = mail_messages.union_one(&message)?;
                if completion_log_message.is_truthy() {
                    events_to_notify = events_to_notify.union_one(&event)?;
                }
            }
        }

        // batch sending at the end
        if force_send.is_truthy() && (notified_attendees.len() as i64) < force_send_limit {
            // Python: `mail_messages.sudo().mail_ids.send_after_commit()`
            mail_messages.sudo(true).recs("mail_ids").await?.call("send_after_commit", &[], &Object::new()).await?;
            // Python: `events_to_notify._message_log_batch(
            //             bodies={event.id: completion_log_message for event in events_to_notify})`
            let mut bodies = Object::new();
            for event in events_to_notify.iter() {
                bodies.insert(super::db_id(&event.id()?)?.to_string(), completion_log_message.clone());
            }
            events_to_notify
                .call("_message_log_batch", &[], &vals! {"bodies": Value::Object(bodies)})
                .await?;
        }
        Ok(Ret::None)
    }
}

// ------------------------------------------------------------
// STATE MANAGEMENT
// ------------------------------------------------------------

method! {
    /// `do_tentative(self)` (calendar_attendee.py:220): makes event invitation
    /// as Tentative.
    pub async fn do_tentative(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `return self.write({'state': 'tentative'})`
        recs.call("write", &[Value::Object(vals! {"state": "tentative"})], &Object::new()).await
    }
}

method! {
    /// `do_accept(self)` (calendar_attendee.py:224): marks event invitation as
    /// Accepted.
    pub async fn do_accept(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for attendee in recs.iter() {
            // Python: `attendee.event_id.message_post(
            //     author_id=attendee.partner_id.id,
            //     body=_("%s has accepted the invitation", attendee.common_name),
            //     subtype_xmlid="calendar.subtype_invitation")`
            let author_id = attendee.recs("partner_id").await?.get("id").await?;
            let common_name = attendee.get("common_name").await?.to_string();
            let mut kwargs = vals! {
                "body": format!("{common_name} has accepted the invitation"),
                "subtype_xmlid": "calendar.subtype_invitation",
            };
            kwargs.insert("author_id".to_string(), author_id);
            attendee.recs("event_id").await?.call("message_post", &[], &kwargs).await?;
        }
        // Python: `return self.write({'state': 'accepted'})`
        recs.call("write", &[Value::Object(vals! {"state": "accepted"})], &Object::new()).await
    }
}

method! {
    /// `do_decline(self)` (calendar_attendee.py:234): marks event invitation
    /// as Declined.
    pub async fn do_decline(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for attendee in recs.iter() {
            // Python: `attendee.event_id.message_post(
            //     author_id=attendee.partner_id.id,
            //     body=_("%s has declined the invitation", attendee.common_name),
            //     subtype_xmlid="calendar.subtype_invitation")`
            let author_id = attendee.recs("partner_id").await?.get("id").await?;
            let common_name = attendee.get("common_name").await?.to_string();
            let mut kwargs = vals! {
                "body": format!("{common_name} has declined the invitation"),
                "subtype_xmlid": "calendar.subtype_invitation",
            };
            kwargs.insert("author_id".to_string(), author_id);
            attendee.recs("event_id").await?.call("message_post", &[], &kwargs).await?;
        }
        // Python: `return self.write({'state': 'declined'})`
        recs.call("write", &[Value::Object(vals! {"state": "declined"})], &Object::new()).await
    }
}
