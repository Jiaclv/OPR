//! The tracking / logging methods of `mail.thread` (`mail_thread.py:546-791`):
//! the overrides of `mail.track.mixin` that generate the tracking messages.
//! The aggregation state of this stage lives in `self.env.cr.precommit.data`
//! in Python — the port's `odoo::sql_db::Callbacks` has no `data` dict yet, so
//! the methods reading or writing it are honest `todo!()`s (see the status
//! file).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{id_key, ret_value};

method! {
    /// `_track_clear(self)` (mail_thread.py:546): clear the tracking state,
    /// including the precommit post info.
    pub async fn _track_clear(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        cx.call_super(recs, args, kwargs).await?;
        // clear post info
        //   self.env.cr.precommit.data.pop(f'mail.tracking.message.{self._name}', None)
        //   self.env.cr.precommit.data.pop(f'mail.tracking.author.{self._name}', None)
        super::shared::precommit_data()?;
        let _ = (format!("mail.tracking.message.{}", recs.model_name()), format!("mail.tracking.author.{}", recs.model_name()));
        Ok(Ret::None)
    }
}

method! {
    /// `_track_execute(self, track_init_values, trackings, track_records=None)`
    /// (mail_thread.py:552): override to generate tracking messages.
    pub async fn _track_execute(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let track_init_values: Value = p.get("track_init_values", Value::Null)?;
        let trackings_value: Value = p.get("trackings", Value::Null)?;
        let track_records: Option<Value> = p.opt("track_records")?;
        p.done()?;
        // override to generate tracking messages
        let super_args = [track_init_values.clone(), trackings_value.clone()];
        let super_kwargs = vals! {"track_records": track_records.clone().unwrap_or(Value::Null)};
        cx.call_super(recs, &super_args, &super_kwargs).await?;

        // log tracking on records
        recs
            .call(
                "_track_log",
                &[track_init_values, trackings_value.clone()],
                &vals! {"track_records": track_records.clone().unwrap_or(Value::Null)},
            )
            .await?;

        // fire template-based message generation
        let trackings = Object::from_value(&trackings_value)?;
        for record_su in recs.iter() {
            let entry = trackings.get(&id_key(&record_su.id()?)?);
            let tracked_fields = entry
                .and_then(Value::as_slice)
                .and_then(|items| items.first())
                .cloned()
                .unwrap_or(Value::Null);
            record_su.call("_track_post_template", &[tracked_fields], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_track_set_log_author(self, author)` (mail_thread.py:571): set the
    /// author (res.partner) of the tracking message for `self`.
    pub async fn _track_set_log_author(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _author: Value = p.get("author", Value::Null)?;
        p.done()?;
        super::shared::precommit_data()?;
        todo!("TODO(port): mail_thread.py:573 writes cr.precommit.data['mail.tracking.author.{{name}}'] (Callbacks has no data dict in the port)")
    }
}

method! {
    /// `_track_set_log_message(self, message)` (mail_thread.py:577): link
    /// tracking to a message logged as body, in addition to subtype
    /// description (if set) and tracking values that make the core content of
    /// tracking message.
    pub async fn _track_set_log_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _message: Value = p.get("message", Value::Null)?;
        p.done()?;
        super::shared::precommit_data()?;
        todo!("TODO(port): mail_thread.py:581 writes cr.precommit.data['mail.tracking.message.{{name}}'] (Callbacks has no data dict in the port)")
    }
}

method! {
    /// `_track_set_log_message_for_target(self, message, track_records)`
    /// (mail_thread.py:585): link tracking to a message logged as body, in
    /// addition to subtype description (if set) and tracking values that make
    /// the core content of tracking message.
    pub async fn _track_set_log_message_for_target(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _message: Value = p.get("message", Value::Null)?;
        let _track_records: Value = p.get("track_records", Value::Null)?;
        p.done()?;
        super::shared::precommit_data()?;
        todo!("TODO(port): mail_thread.py:589 writes cr.precommit.data['mail.tracking.target.message.{{name}}'] (Callbacks has no data dict in the port)")
    }
}

method! {
    /// `_track_add(self, initial_values, end_values=None, fields_info=None,
    /// author=None, body=None)` (mail_thread.py:597): override to add log info.
    pub async fn _track_add(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let initial_values: Value = p.get("initial_values", Value::Null)?;
        let end_values: Option<Value> = p.opt("end_values")?;
        let fields_info: Option<Value> = p.opt("fields_info")?;
        let author: Option<Value> = p.opt("author")?;
        let body: Option<Value> = p.opt("body")?;
        p.done()?;
        // override to add log info
        let super_kwargs = vals! {
            "end_values": end_values.unwrap_or(Value::Null),
            "fields_info": fields_info.unwrap_or(Value::Null),
            "author": author.clone().unwrap_or(Value::Null),
            "body": body.clone().unwrap_or(Value::Null),
        };
        cx.call_super(recs, &[initial_values], &super_kwargs).await?;
        // set log author and message if given
        if author.as_ref().is_some_and(Value::is_truthy) {
            recs.call("_track_set_log_author", &[author.unwrap()], &Object::new()).await?;
        }
        if body.as_ref().is_some_and(Value::is_truthy) {
            recs.call("_track_set_log_message", &[body.unwrap()], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_track_record(self, records, track_fnames, initial_values=None,
    /// end_values=None, author=None, body=None)` (mail_thread.py:613):
    /// override to add log info for the tracking target records.
    pub async fn _track_record(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let records: Value = p.get("records", Value::Null)?;
        let track_fnames: Value = p.get("track_fnames", Value::Null)?;
        let initial_values: Option<Value> = p.opt("initial_values")?;
        let end_values: Option<Value> = p.opt("end_values")?;
        let author: Option<Value> = p.opt("author")?;
        let body: Option<Value> = p.opt("body")?;
        p.done()?;
        // override to add log info
        let super_kwargs = vals! {
            "initial_values": initial_values.unwrap_or(Value::Null),
            "end_values": end_values.unwrap_or(Value::Null),
            "author": author.clone().unwrap_or(Value::Null),
            "body": body.clone().unwrap_or(Value::Null),
        };
        cx.call_super(recs, &[records.clone(), track_fnames], &super_kwargs).await?;
        // set log author and message for tracking target
        if author.as_ref().is_some_and(Value::is_truthy) {
            recs.call("_track_set_log_author", &[author.unwrap()], &Object::new()).await?;
        }
        if body.as_ref().is_some_and(Value::is_truthy) {
            recs
                .call("_track_set_log_message_for_target", &[body.unwrap(), records], &Object::new())
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_track_log(self, track_init_values, trackings, track_records=None)`
    /// (mail_thread.py:630): generate message for each record, based on
    /// generated trackings. It contains the tracked updated values. This
    /// message can be linked to a 'mail.message.subtype' given by the
    /// `_track_log_get_default_subtype` method.
    pub async fn _track_log(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _track_init_values: Value = p.get("track_init_values", Value::Null)?;
        let _trackings: Value = p.get("trackings", Value::Null)?;
        let _track_records: Option<Value> = p.opt("track_records")?;
        p.done()?;
        // find content to log as body: the bodies and authors come from
        // `self.env.cr.precommit.data`
        super::shared::precommit_data()?;
        todo!("TODO(port): mail_thread.py:647-653 reads cr.precommit.data (bodies/authors); needs a data dict on odoo::sql_db::Callbacks")
    }
}

method! {
    /// `_track_log_get_default_body(self, track_init_values)` (mail_thread.py:694):
    /// get a default log message content based on tracked and updated fields.
    pub async fn _track_log_get_default_body(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _track_init_values: Value = p.get("track_init_values", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(v!("")))
    }
}

method! {
    /// `_track_log_get_default_subtype(self, track_init_values)` (mail_thread.py:706):
    /// give the subtype triggered by the changes on the record according to
    /// values that have been updated.
    ///
    /// :returns: MailMessageSubtype record (may be void for pure logs)
    pub async fn _track_log_get_default_subtype(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _track_init_values: Value = p.get("track_init_values", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        Ok(Ret::Records(recs.env().model("mail.message.subtype")))
    }
}

method! {
    /// `_track_clear_for_template(self)` (mail_thread.py:721): clear
    /// template-based only tracking.
    pub async fn _track_clear_for_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        super::shared::precommit_data()?;
        todo!("TODO(port): mail_thread.py:723 pops cr.precommit.data['mail.tracking.create.{{name}}'] (Callbacks has no data dict in the port)")
    }
}

method! {
    /// `_track_prepare_for_template(self, field_names)` (mail_thread.py:725):
    /// prepare template-based message generation based on changes.
    pub async fn _track_prepare_for_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _field_names: Value = p.get("field_names", Value::Null)?;
        p.done()?;
        super::shared::precommit_data()?;
        todo!("TODO(port): mail_thread.py:727 registers a precommit callback and fills cr.precommit.data['mail.tracking.create.{{name}}'] (Callbacks has no data dict in the port)")
    }
}

method! {
    /// `_track_finalize_for_template(self)` (mail_thread.py:731): generate
    /// template-based message generation for records that have been prepared.
    pub async fn _track_finalize_for_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        super::shared::precommit_data()?;
        todo!("TODO(port): mail_thread.py:734 reads cr.precommit.data['mail.tracking.create.{{name}}'] (Callbacks has no data dict in the port)")
    }
}

method! {
    /// `_track_post_template(self, tracked_fields)` (mail_thread.py:749): based
    /// on a tracking, post a message based on a template, as defined by
    /// ``_track_template`` parameters. Implements automatic posting of
    /// formatted messages e.g. stage change triggering automatic email.
    pub async fn _track_post_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let tracked_fields: Value = p.get("tracked_fields", Value::Null)?;
        p.done()?;
        if recs.is_empty() || !tracked_fields.is_truthy() {
            return Ok(Ret::Value(v!(true)));
        }
        let templates = match recs
            .call("_track_template_parameters", &[tracked_fields], &Object::new())
            .await
        {
            Ok(templates) => ret_value(templates, "_track_template_parameters")?,
            // Python: `except MissingError: if not self.exists(): return; raise`
            Err(err) if matches!(err, OdooError::MissingError(_)) => {
                if recs.exists().await?.is_empty() {
                    return Ok(Ret::None);
                }
                return Err(err);
            }
            Err(err) => return Err(err),
        };

        let default_composition_mode =
            if recs.len() != 1 { "mass_mail" } else { "comment" }.to_string();
        // templates: {key: (template record, post kwargs)} — the template
        // recordset travels as its ids through the `Value` boundary.
        let templates_obj = Object::from_value(&templates)?;
        for (_key, entry) in templates_obj {
            let items = entry
                .as_slice()
                .ok_or_else(|| OdooError::internal("_track_template_parameters entries should be (template, kwargs) pairs"))?
                .to_vec();
            let template = items.first().cloned().unwrap_or(Value::Null);
            let mut post_kwargs = match items.get(1) {
                Some(Value::Object(kwargs)) => kwargs.clone(),
                _ => Object::new(),
            };
            if !template.is_truthy() {
                continue;
            }
            let composition_mode = post_kwargs
                .shift_remove("composition_mode")
                .map(|mode| mode.to_string())
                .filter(|mode| !mode.is_empty())
                .unwrap_or_else(|| default_composition_mode.clone());
            // by default, allow sending stage updates to author
            post_kwargs.entry("message_type".to_string()).or_insert(v!("auto_comment"));
            post_kwargs.entry("notify_author_mention".to_string()).or_insert(v!(true));
            if composition_mode == "mass_mail" {
                recs.call("message_mail_with_source", &[template], &post_kwargs).await?;
            } else {
                recs.call("message_post_with_source", &[template], &post_kwargs).await?;
            }
        }
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `_track_template_parameters(self, tracked_fields)` (mail_thread.py:780):
    /// model-based template send parameters, based on a set of tracked updated
    /// fields (given by their names). Parameters are classic mail posting or
    /// email sending parameters (see `_track_post_template`).
    ///
    /// :return: a dict of parameters. Keys are fields triggering template
    ///     sending e.g. 'stage_id'. Values are 2-elements tuples. First is the
    ///     MailTemplate to send. Second are values to give to composer / sender.
    pub async fn _track_template_parameters(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _tracked_fields: Value = p.get("tracked_fields", Value::Null)?;
        p.done()?;
        Ok(Ret::Value(Value::Object(Object::new())))
    }
}
