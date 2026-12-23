//! The tracking / logging methods of `mail.thread` (`mail_thread.py:546-791`):
//! the overrides of `mail.track.mixin` that generate the tracking messages.
//!
//! The aggregation state of this stage lives in `self.env.cr.precommit.data`
//! in Python — the port's `odoo::sql_db::Callbacks` carries the same
//! `data` dict (`data_get` / `data_pop` / `data_set` / `data_mut`, cleared by
//! `run()`), keyed like the Python dict but by the string form of the record
//! ids (`Object` keys are strings) and holding `Value`s: the author travels as
//! its id where Python stores a recordset (`_track_log` only reads
//! `authors[record.id].id`), and a `track_records` / `records` argument that
//! the Python reads `._name` on travels as `[model_name, [ids...]]`
//! ([`shared::model_and_ids_of_value`]).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{data_entry, db_id, db_ids_of_value, id_key, model_and_ids_of_value, ret_value};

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
        let cr = recs.env().cr();
        let _ = cr.precommit.data_pop(&format!("mail.tracking.message.{}", recs.model_name()));
        let _ = cr.precommit.data_pop(&format!("mail.tracking.author.{}", recs.model_name()));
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
            let entry = trackings.get(&id_key(&record_su.id()?));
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
        let author: Value = p.get("author", Value::Null)?;
        p.done()?;
        // Python stores the author recordset in the precommit data; the port's
        // data carries `Value`s, so the author travels as its id (`_track_log`
        // only reads `authors[record.id].id`)
        let author_id = db_ids_of_value(&author)
            .first()
            .copied()
            .map(Value::Int)
            .unwrap_or(Value::Bool(false));
        let key = format!("mail.tracking.author.{}", recs.model_name());
        let record_keys: Vec<String> = recs.ids().iter().map(|id| id_key(id)).collect();
        recs.env().cr().precommit.data_mut(move |data| {
            let authors = data_entry(data, &key);
            for record_key in &record_keys {
                authors.insert(record_key.clone(), author_id.clone());
            }
        });
        Ok(Ret::None)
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
        let message: Value = p.get("message", Value::Null)?;
        p.done()?;
        let key = format!("mail.tracking.message.{}", recs.model_name());
        let record_keys: Vec<String> = recs.ids().iter().map(|id| id_key(id)).collect();
        recs.env().cr().precommit.data_mut(move |data| {
            let body_values = data_entry(data, &key);
            for record_key in &record_keys {
                body_values.insert(record_key.clone(), message.clone());
            }
        });
        Ok(Ret::None)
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
        let message: Value = p.get("message", Value::Null)?;
        let track_records: Value = p.get("track_records", Value::Null)?;
        p.done()?;
        // the precommit key carries `track_records._name` — the recordset
        // travels as [model_name, [ids...]]
        let (track_records_model, track_records_ids) = model_and_ids_of_value(&track_records);
        let model = track_records_model.ok_or_else(|| {
            OdooError::internal(
                "track_records must travel as [model_name, [ids...]] so the precommit key can carry recordset._name",
            )
        })?;
        let key = format!("mail.tracking.target.message.{model}");
        let self_name = recs.model_name().to_string();
        let target_keys: Vec<String> = track_records_ids.iter().map(|id| id_key(id)).collect();
        let parent_keys: Vec<String> = recs.ids().iter().map(|id| id_key(id)).collect();
        recs.env().cr().precommit.data_mut(move |data| {
            let body_values = data_entry(data, &key);
            for target_key in &target_keys {
                let per_target = data_entry(body_values, target_key);
                let per_model = data_entry(per_target, &self_name);
                for parent_key in &parent_keys {
                    per_model.insert(parent_key.clone(), message.clone());
                }
            }
        });
        Ok(Ret::None)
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

/// The precommit-data entry of `key` as an `Object` (`data.get(key, {})`).
fn data_object(value: Option<Value>) -> Object {
    match value {
        Some(Value::Object(map)) => map,
        _ => Object::new(),
    }
}

/// `get_int = self.env['ir.config_parameter'].sudo().get_int`.
async fn config_get_int(recs: &Records, key: &str) -> OdooResult<i64> {
    let value = ret_value(
        recs.env()
            .model("ir.config_parameter")
            .sudo(true)
            .call("get_int", &[v!(key)], &Object::new())
            .await?,
        "ir.config_parameter.get_int",
    )?;
    Ok(value.as_i64().unwrap_or(0))
}

method! {
    /// `_track_log(self, track_init_values, trackings, track_records=None)`
    /// (mail_thread.py:630): generate message for each record, based on
    /// generated trackings. It contains the tracked updated values. This
    /// message can be linked to a 'mail.message.subtype' given by the
    /// `_track_log_get_default_subtype` method.
    ///
    /// :param dict[int, ValuesType] track_init_values: mapping
    ///     {record_id: initial_values} where initial_values is a dict {field_name: value, ... }
    /// :param dict[int, tuple[set[str], list[ValuesType]]] trackings: for
    ///     each existing record, changes and generated tracking values
    pub async fn _track_log(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let track_init_values: Value = p.get("track_init_values", Value::Null)?;
        let trackings_value: Value = p.get("trackings", Value::Null)?;
        let track_records: Option<Value> = p.opt("track_records")?;
        p.done()?;
        let cr = recs.env().cr();

        // find content to log as body
        // (`track_records` travels as [model_name, [ids...]]; the Python reads
        // `track_records._name` for the precommit key, and a falsy recordset —
        // an empty id list here — takes the `else` branch)
        let (track_records_model, track_records_ids) =
            track_records.as_ref().map(model_and_ids_of_value).unwrap_or_default();
        let bodies = if !track_records_ids.is_empty() {
            let model = track_records_model.ok_or_else(|| {
                OdooError::internal(
                    "track_records must travel as [model_name, [ids...]] so the precommit key can carry recordset._name",
                )
            })?;
            let first_id = id_key(track_records_ids.first().expect("the ids are non-empty"));
            let target_bodies =
                data_object(cr.precommit.data_get(&format!("mail.tracking.target.message.{model}")));
            let per_target = data_object(target_bodies.get(&first_id).cloned());
            data_object(per_target.get(recs.model_name()).cloned())
        } else {
            data_object(cr.precommit.data_get(&format!("mail.tracking.message.{}", recs.model_name())))
        };
        let authors =
            data_object(cr.precommit.data_get(&format!("mail.tracking.author.{}", recs.model_name())));

        // log_vars_by_author = defaultdict(dict): author id -> record id -> vars
        let mut log_vars_by_author: Vec<(Option<i64>, Vec<(i64, Object)>)> = Vec::new();
        let trackings = Object::from_value(&trackings_value)?;
        let track_init = Object::from_value(&track_init_values)?;
        for record in recs.iter() {
            let record_id = record.id()?;
            let record_key = id_key(&record_id);
            let entry = trackings.get(&record_key).and_then(Value::as_slice);
            let (changes, tracking_values) = match entry {
                Some(items) => (
                    items.first().cloned().unwrap_or(Value::Null),
                    items.get(1).cloned().unwrap_or(Value::Null),
                ),
                None => (Value::Null, Value::Null),
            };
            if !changes.is_truthy() {
                continue;
            }

            // record_init_values = {col_name: track_init_values[record.id][col_name]
            //                        for col_name in changes}
            let record_init = track_init
                .get(&record_key)
                .and_then(Value::as_object)
                .ok_or_else(|| {
                    OdooError::internal(format!(
                        "mail.tracking: no initial values for record {record_key}"
                    ))
                })?;
            let mut record_init_values = Object::new();
            for col in changes.as_slice().unwrap_or_default() {
                let Some(col_name) = col.as_str() else { continue };
                let value = record_init.get(col_name).ok_or_else(|| {
                    OdooError::internal(format!(
                        "mail.tracking: no initial value for field {col_name:?} of record {record_key}"
                    ))
                })?;
                record_init_values.insert(col_name.to_string(), value.clone());
            }
            // find subtypes and post messages or log if no subtype found
            let subtype = match record
                .call(
                    "_track_log_get_default_subtype",
                    &[Value::Object(record_init_values.clone())],
                    &Object::new(),
                )
                .await?
            {
                Ret::Records(subtype) => subtype,
                _ => {
                    return Err(OdooError::internal(
                        "_track_log_get_default_subtype did not return records",
                    ))
                }
            };
            // the author travels as its id (Python stores the recordset and reads
            // `authors[record.id].id`)
            let author_id = authors.get(&record_key).and_then(Value::as_i64);
            // _track_set_log_message takes priority over _track_log_get_default_body
            // even if it's an empty string
            let body = match bodies.get(&record_key) {
                Some(body) => body.clone(),
                None => ret_value(
                    record
                        .call(
                            "_track_log_get_default_body",
                            &[Value::Object(record_init_values)],
                            &Object::new(),
                        )
                        .await?,
                    "_track_log_get_default_body",
                )?,
            };
            if !subtype.is_empty() {
                let post_kwargs = vals! {
                    "body": body,
                    "author_id": author_id.map(Value::Int).unwrap_or(Value::Null),
                    "subtype_id": db_id(&subtype.id()?)?,
                    "message_type": "tracking",
                    "tracking_values": tracking_values.clone(),
                };
                record.call("message_post", &[], &post_kwargs).await?;
            } else if tracking_values.is_truthy() {
                let record_db_id = db_id(&record_id)?;
                let vars = vals! {
                    "body": body,
                    "tracking_values": tracking_values,
                };
                match log_vars_by_author.iter_mut().find(|(key, _)| *key == author_id) {
                    Some((_, records)) => records.push((record_db_id, vars)),
                    None => log_vars_by_author.push((author_id, vec![(record_db_id, vars)])),
                }
            }
        }

        // batch_size = get_int('mail.batch_size') or 50 — be sure to not have 0,
        // as otherwise no iteration is done
        let batch_size = config_get_int(recs, "mail.batch_size").await?;
        let batch_size = if batch_size == 0 { 50 } else { batch_size };
        for (author_id, log_vars_by_record) in log_vars_by_author {
            let keys: Vec<i64> = log_vars_by_record.iter().map(|(id, _)| *id).collect();
            for chunk in odoo_tools::misc::split_every(batch_size as usize, keys) {
                let mut bodies_by_record = Object::new();
                let mut tracking_values_by_record = Object::new();
                for record_id in &chunk {
                    let vars = log_vars_by_record
                        .iter()
                        .find(|(id, _)| id == record_id)
                        .map(|(_, vars)| vars.clone())
                        .unwrap_or_default();
                    bodies_by_record
                        .insert(record_id.to_string(), vars.get("body").cloned().unwrap_or(Value::Null));
                    tracking_values_by_record.insert(
                        record_id.to_string(),
                        vars.get("tracking_values").cloned().unwrap_or(Value::Null),
                    );
                }
                recs.browse(chunk.iter().copied().map(Id::Db).collect::<Vec<_>>())
                    .call(
                        "_message_log_batch",
                        &[],
                        &vals! {
                            "bodies": Value::Object(bodies_by_record),
                            "author_id": author_id.map(Value::Int).unwrap_or(Value::Null),
                            "message_type": "tracking",
                            "tracking_values": Value::Object(tracking_values_by_record),
                        },
                    )
                    .await?;
            }
        }
        Ok(Ret::None)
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
        // `data.pop(f'mail.tracking.create.{self._name}', None)`
        let _ = recs
            .env()
            .cr()
            .precommit
            .data_pop(&format!("mail.tracking.create.{}", recs.model_name()));
        Ok(Ret::None)
    }
}

method! {
    /// `_track_prepare_for_template(self, field_names)` (mail_thread.py:725):
    /// prepare template-based message generation based on changes.
    pub async fn _track_prepare_for_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_names: Value = p.get("field_names", Value::Null)?;
        p.done()?;
        let cr = recs.env().cr();
        // `precommit.add(self._track_finalize_for_template)` — the callback
        // bound to this recordset
        let recs_for_callback = recs.clone();
        cr.precommit.add(move || {
            let recs = recs_for_callback;
            Box::pin(async move {
                recs.call("_track_finalize_for_template", &[], &Object::new()).await.map(|_| ())
            })
        });
        let key = format!("mail.tracking.create.{}", recs.model_name());
        let field_names_value = field_names;
        // `for record in self.filtered(lambda r: r.id)`
        let kept_keys: Vec<String> = recs
            .filtered(|record| {
                Box::pin(async move { Ok(record.id().is_ok_and(|id| id.is_truthy())) })
            })
            .await?
            .ids()
            .iter()
            .map(|id| id_key(id))
            .collect();
        cr.precommit.data_mut(move |data| {
            let create_data = data_entry(data, &key);
            for record_key in &kept_keys {
                create_data.insert(record_key.clone(), field_names_value.clone());
            }
        });
        Ok(Ret::None)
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
        let cr = recs.env().cr();
        let key = format!("mail.tracking.create.{}", recs.model_name());
        let precommit_data = cr.precommit.data_get(&key).unwrap_or_else(|| Value::Object(Object::new()));
        let precommit_obj = Object::from_value(&precommit_data)?;
        // ids = [id_ for id_, vals in precommit_data.items() if vals] — the keys
        // are the id strings this unit wrote
        let mut ids: Vec<Id> = Vec::new();
        for (entry_key, vals) in &precommit_obj {
            if vals.is_truthy() {
                if let Ok(id) = entry_key.parse::<i64>() {
                    ids.push(Id::Db(id));
                }
            }
        }
        if ids.is_empty() {
            return Ok(Ret::None);
        }

        // Clean the context to get rid of residual default_* keys that could
        // cause issues afterward during the mail.message generation.
        // sudo: be sure to compute end values whatever current user ACLs
        let cleaned = odoo_tools::misc::clean_context(recs.env().context());
        let records_su = recs
            .with_context(odoo_orm::records::ContextReplace(cleaned))
            .browse(ids)
            .sudo(true);
        let records_su = match records_su.call("_fallback_lang", &[], &Object::new()).await? {
            Ret::Records(records) => records,
            _ => return Err(OdooError::internal("_fallback_lang did not return records")),
        };
        for record_su in records_su.iter() {
            let record_key = id_key(&record_su.id()?);
            let field_names = precommit_obj.get(&record_key).cloned().unwrap_or(Value::Null);
            record_su.call("_track_post_template", &[field_names], &Object::new()).await?;
        }

        recs.call("_track_clear_for_template", &[], &Object::new()).await?;
        Ok(Ret::Value(precommit_data))
    }
}

method! {
    /// `_track_post_template(self, tracked_fields)` (mail_thread.py:749): based
    /// on a tracking, post a message based on a template, as defined by
    /// ``_track_template`` parameters. Implements automatic posting of
    /// formatted messages e.g. stage change triggering automatic email.
    ///
    /// :param Iterable[str] tracked_fields: name of fields being tracked and updated;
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
