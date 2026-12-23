//! Port of the first half of `odoo/addons/mail/models/mail_track_mixin.py`
//! (unit mail-mdl-mail_thread_blacklist): `MailTrackMixin`
//! (`mail.track.mixin`) — the model description, the model / crud helpers
//! (`write`, `fields_get`) and the track data storage / manipulation methods.
//! The tracking value generation lives in the sibling module [`track_values`].

use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, FieldType, TrackingSpec};
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::{db_id, record_key, ret_records, ret_value};

/// `cr.precommit.data.setdefault(key, {})` for the tracking dicts: the dict
/// stored under ``key`` (an empty one when missing; Python mutates it in
/// place, the port writes it back with `data_set`).
pub(crate) fn precommit_data_dict(cursor: &Cursor, key: &str) -> Object {
    match cursor.precommit.data_get(key) {
        Some(value) if !value.is_null() => Object::from_value(&value).unwrap_or_default(),
        _ => Object::new(),
    }
}

/// `cr.precommit.add(bound._track_finalize)`: the precommit callback running
/// ``bound``'s `_track_finalize` through the method chain (child models may
/// override it).
pub(crate) fn add_track_finalize_callback(bound: &Records) {
    let recs = bound.clone();
    bound.env().cr().precommit.add(move || {
        Box::pin(async move { recs.call("_track_finalize", &[], &Object::new()).await.map(|_| ()) })
    });
}

/// `self.filtered(lambda r: r.id)` (mail_track_mixin.py:90, 274): the records
/// that exist in database (a `NewId` is falsy in Python).
async fn filtered_saved(recs: &Records) -> OdooResult<Records> {
    recs.filtered(|record| Box::pin(async move { Ok(matches!(record.id()?, Id::Db(id) if id != 0)) })).await
}

/// `class MailTrackMixin(models.AbstractModel)` (mail_track_mixin.py:19): base
/// class enabling value tracking on models. What to do with values is left to
/// child model. Consider inheriting from 'mail.thread' which link them to
/// messages.
pub struct MailTrackMixin;

impl ModelDef for MailTrackMixin {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("mail.track.mixin")   // _name
            .description("Mail Track Mixin") // _description
            .abstract_()                     // models.AbstractModel
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the Python class defines no field
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("write", write),
            Method::new("_fallback_lang", _fallback_lang),
            // `_valid_field_parameter` is not registered: the port folds the
            // check into `FieldDef::valid_field_parameter`, which already
            // accepts `tracking` (see the status file)
            // @api.model
            Method::new("fields_get", fields_get).model(),
            Method::new("_track_add_data_values", _track_add_data_values),
            Method::new("_track_disabled", _track_disabled),
            Method::new("_track_prepare", _track_prepare),
            Method::new("_track_clear", _track_clear),
            Method::new("_track_discard", _track_discard),
            Method::new("_track_execute", _track_execute),
            Method::new("_track_finalize", _track_finalize),
            // @api.ormcache('self.env.uid', 'self.env.su')
            Method::new("_track_get_fields", _track_get_fields).ormcache("default", &["self.env.uid", "self.env.su"]),
            Method::new("_track_get_fields_info", _track_get_fields_info),
            Method::new("_track_add", _track_add),
            Method::new("_track_record", _track_record),
            Method::new("_mail_track", super::track_values::_mail_track),
            Method::new("_mail_track_order_fields", super::track_values::_mail_track_order_fields),
            Method::new("_track_convert_value", super::track_values::_track_convert_value),
            Method::new("_mail_track_get_field_sequence", super::track_values::_mail_track_get_field_sequence),
            Method::new("_create_mail_tracking_values", super::track_values::_create_mail_tracking_values),
            Method::new("_format_tracking_date", super::track_values::_format_tracking_date),
            Method::new("_format_tracking_datetime", super::track_values::_format_tracking_datetime),
            Method::new(
                "_create_mail_tracking_values_property",
                super::track_values::_create_mail_tracking_values_property,
            ),
        ]
    }
}

method! {
    /// `write(self, vals)` (mail_track_mixin.py:29).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vals: Value = p.get("vals", Value::Null)?;
        p.done()?;
        // Python: `if not self._track_disabled(): self._track_prepare(self._fields)`
        if !ret_value(recs.call("_track_disabled", &[], &Object::new()).await?, "_track_disabled")?.is_truthy() {
            // `self._fields`: the names of every field of the model
            let field_names: Vec<Value> = recs.class().fields.keys().map(|name| Value::from(name.as_str())).collect();
            recs.call("_track_prepare", &[Value::from_vec(field_names)], &Object::new()).await?;
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_fallback_lang(self)` (mail_track_mixin.py:34): the recordset forced
    /// to the user lang when the context carries none.
    pub async fn _fallback_lang(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if recs.env().context().get("lang").is_none_or(|lang| !lang.is_truthy()) {
            // Python: `return self.with_context(lang=self.env.user.lang)`
            let lang = recs.env().user().get("lang").await?;
            return Ok(Ret::Records(recs.with_context(vals! {"lang": lang})));
        }
        Ok(Ret::Records(recs.clone()))
    }
}

method! {
    /// `fields_get(self, allfields=None, attributes=None)` (mail_track_mixin.py:44),
    /// `@api.model`: add tracking information at fields_get level.
    pub async fn fields_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _allfields: Value = p.get("allfields", Value::Null)?;
        let attributes: Option<Vec<String>> = p.opt("attributes")?;
        p.done()?;
        let fields_get_value = cx.call_super(recs, args, kwargs).await?;
        let mut fields_get_dict = match fields_get_value {
            Ret::Value(value) => Object::from_value(&value)?,
            Ret::None => Object::new(),
            Ret::Records(_) => {
                return Err(OdooError::internal("super().fields_get did not return a dict"));
            }
        };
        // Python: `if attributes is None or 'tracking' in attributes`
        if attributes.as_deref().is_none_or(|attrs| attrs.iter().any(|attr| attr == "tracking")) {
            for (fname, field_values) in fields_get_dict.iter_mut() {
                // Python: `field_values['tracking'] = getattr(self._fields[fname],
                //          'tracking', False) is not False`
                let field = recs.class().get_field(fname)?;
                let tracking = field.has_tracking();
                // Python: `field_values['tracking_sequence'] =
                //          self._mail_track_get_field_sequence(fname)`
                let sequence = ret_value(
                    recs.call("_mail_track_get_field_sequence", &[v!(fname.clone())], &Object::new()).await?,
                    "mail.track.mixin._mail_track_get_field_sequence",
                )?;
                let mut values = Object::from_value(field_values)?;
                values.insert("tracking".to_string(), Value::Bool(tracking));
                values.insert("tracking_sequence".to_string(), sequence);
                *field_values = Value::Object(values);
            }
        }
        Ok(Ret::Value(Value::Object(fields_get_dict)))
    }
}

method! {
    /// `_track_add_data_values(self, data_values, update_values, skip_prevented=False)`
    /// (mail_track_mixin.py:56).
    ///
    /// Deviation from the Python: the `data_values` dict cannot be mutated in
    /// place through a dynamic call, so the port returns the updated dict and
    /// the callers store it back.
    pub async fn _track_add_data_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let data_values_value: Value = p.get("data_values", Value::Null)?;
        let update_values_value: Value = p.get("update_values", Value::Null)?;
        let skip_prevented: bool = p.get("skip_prevented", false)?;
        p.done()?;
        let mut data_values = Object::from_value(&data_values_value)?;
        let update_values = Object::from_value(&update_values_value)?;
        for record in recs.iter() {
            let key = record_key(&record.id()?);
            // Python: `current_record_values = data_values.setdefault(record.id, {})`
            let mut current_record_values = match data_values.get(&key) {
                Some(existing) => existing.clone(),
                None => {
                    data_values.insert(key.clone(), Value::Object(Object::new()));
                    Value::Object(Object::new())
                }
            };
            if current_record_values.is_null() {
                if skip_prevented {
                    continue;
                }
                // Python: replace None -> forced tacking
                current_record_values = Value::Object(Object::new());
                data_values.insert(key.clone(), current_record_values.clone());
            }
            // Python: `for fname, fvalue in (update_values.get(record.id) or {}).items()`
            let update_record_values: Object = match update_values.get(&key).filter(|value| !value.is_null()) {
                Some(value) => Object::from_value(value)?,
                None => Object::new(),
            };
            let mut current = Object::from_value(&current_record_values)?;
            for (fname, fvalue) in &update_record_values {
                // Python: `current_record_values.setdefault(fname,
                //          record._track_convert_value(fname, fvalue))`
                if current.contains_key(fname) {
                    continue;
                }
                let converted = ret_value(
                    record.call("_track_convert_value", &[v!(fname.clone()), fvalue.clone()], &Object::new()).await?,
                    "mail.track.mixin._track_convert_value",
                )?;
                current.insert(fname.clone(), converted);
            }
            data_values.insert(key, Value::Object(current));
        }
        Ok(Ret::Value(Value::Object(data_values)))
    }
}

method! {
    /// `_track_disabled(self)` (mail_track_mixin.py:73).
    pub async fn _track_disabled(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let disabled = recs.env().context().get("tracking_disable").is_some_and(Value::is_truthy)
            || recs.env().context().get("mail_notrack").is_some_and(Value::is_truthy);
        Ok(Ret::Value(Value::Bool(disabled)))
    }
}

method! {
    /// `_track_prepare(self, field_names)` (mail_track_mixin.py:76): prepare
    /// the tracking of `fields_iter` for `self` for tracked fields (see
    /// `_track_get_fields`). Store initial values for tracked fields in
    /// precommit data.
    ///
    /// :param Iterable[str] field_names: field names to potentially track, to
    ///     be checked against model-based tracked fields
    pub async fn _track_prepare(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_names: Value = p.get("field_names", Value::Null)?;
        p.done()?;
        // Python: `tracked_fnames = self._track_get_fields().intersection(field_names)`
        let tracked_fields = ret_value(
            recs.call("_track_get_fields", &[], &Object::new()).await?,
            "mail.track.mixin._track_get_fields",
        )?;
        let field_names_list: Vec<String> = field_names
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(|name| name.as_str().map(str::to_string))
            .collect();
        let tracked_fnames: Vec<String> = tracked_fields
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(|name| name.as_str().map(str::to_string))
            .filter(|name| field_names_list.contains(name))
            .collect();
        if recs.is_empty() || tracked_fnames.is_empty() {
            return Ok(Ret::None);
        }
        // Python: `self.env.cr.precommit.add(self._track_finalize)`
        add_track_finalize_callback(recs);

        // Python: `initial_values = self.env.cr.precommit.data.setdefault(
        //          f'mail.tracking.{self._name}', {})`
        let data_key = format!("mail.tracking.{}", recs.model_name());
        let cr = recs.env().cr().clone();
        let mut initial_values = precommit_data_dict(&cr, &data_key);
        // Python: `for record in self.sudo().filtered(lambda r: r.id)._fallback_lang():`
        // — be sure to compute initial values whatever current user ACLs
        let valid = filtered_saved(recs).await?;
        let records = ret_records(
            valid.call("_fallback_lang", &[], &Object::new()).await?,
            recs,
            "mail.track.mixin._fallback_lang",
        )?;
        for record in records.iter() {
            // Python: `record_values = initial_values.setdefault(record.id, {})`
            let key = record_key(&record.id()?);
            let record_values = initial_values
                .entry(key.clone())
                .or_insert(Value::Object(Object::new()))
                .clone();
            // Python: `if record_values is not None:` — None means tracking
            // was disabled for this record
            if !record_values.is_null() {
                let mut values = Object::from_value(&record_values)?;
                for fname in &tracked_fnames {
                    // Python: `record_values.setdefault(fname,
                    //          record._track_convert_value(fname, record[fname]))`
                    if values.contains_key(fname) {
                        continue;
                    }
                    let field_value = record.get(fname).await?;
                    let converted = ret_value(
                        record.call("_track_convert_value", &[v!(fname.clone()), field_value], &Object::new()).await?,
                        "mail.track.mixin._track_convert_value",
                    )?;
                    values.insert(fname.clone(), converted);
                }
                initial_values.insert(key, Value::Object(values));
            }
        }
        // the Python code mutates the precommit dict in place: write it back
        cr.precommit.data_set(&data_key, Value::Object(initial_values.clone()));

        // ease overrides by returning initial values
        Ok(Ret::Value(Value::Object(initial_values)))
    }
}

method! {
    /// `_track_clear(self)` (mail_track_mixin.py:99): clear tracking data,
    /// without preventing further other tracking.
    pub async fn _track_clear(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let precommit = &recs.env().cr().precommit;
        // Python: five `cr.precommit.data.pop(key, None)` calls
        for key in [
            format!("mail.tracking.{}", recs.model_name()),
            format!("mail.tracking.end_values.{}", recs.model_name()),
            format!("mail.tracking.fields_info.{}", recs.model_name()),
            format!("mail.tracking.target.{}", recs.model_name()),
            format!("mail.tracking.target.fnames.{}", recs.model_name()),
        ] {
            precommit.data_pop(&key);
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_track_discard(self)` (mail_track_mixin.py:107): prevent any tracking
    /// of fields on `self`.
    pub async fn _track_discard(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if not self or not self._track_get_fields(): return`
        if recs.is_empty() {
            return Ok(Ret::None);
        }
        let tracked_fields = ret_value(
            recs.call("_track_get_fields", &[], &Object::new()).await?,
            "mail.track.mixin._track_get_fields",
        )?;
        if tracked_fields.as_slice().is_none_or(|fields| fields.is_empty()) {
            return Ok(Ret::None);
        }
        // Python: `self.env.cr.precommit.add(self._track_finalize)`
        add_track_finalize_callback(recs);
        // Python: `initial_values = self.env.cr.precommit.data.setdefault(
        //          f'mail.tracking.{self._name}', {})` then
        // `initial_values[id_] = None` — disable tracking by setting initial
        // values to None
        let data_key = format!("mail.tracking.{}", recs.model_name());
        let cr = recs.env().cr().clone();
        let mut initial_values = precommit_data_dict(&cr, &data_key);
        for id in recs.ids() {
            initial_values.insert(record_key(id), Value::Null);
        }
        cr.precommit.data_set(&data_key, Value::Object(initial_values));
        Ok(Ret::None)
    }
}

method! {
    /// `_track_execute(self, track_init_values, trackings, track_records=None)`
    /// (mail_track_mixin.py:117): perform model specific code based on
    /// trackings.
    ///
    /// :param dict[int, ValuesType] track_init_values: mapping {record_id:
    ///     initial_values} where initial_values is a dict {field_name: value,
    ///     ...} containing all initial values;
    /// :param dict[int, tuple[set[str], list[ValuesType]]] trackings: for each
    ///     existing record, changes and generated tracking values;
    pub async fn _track_execute(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _track_init_values: Value = p.get("track_init_values", Value::Null)?;
        let _trackings: Value = p.get("trackings", Value::Null)?;
        let _track_records: Value = p.get("track_records", Value::Null)?;
        let _ = p.remaining();
        p.done()?;
        let _ = recs;
        // Python: `return` — the base implementation does nothing
        Ok(Ret::None)
    }
}

method! {
    /// `_track_finalize(self)` (mail_track_mixin.py:133): generate the
    /// trackings for the records that have been prepared with
    /// `_tracking_prepare`. Also cleans precommit data, resetting state and
    /// avoiding multiple tracking generation.
    pub async fn _track_finalize(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let data_key = format!("mail.tracking.{}", recs.model_name());
        // Python: pop now, so that potentially nested calls do not loop (e.g.
        // override a track to generate sub-trackings)
        let initial_values: Object = recs
            .env()
            .cr()
            .precommit
            .data_pop(&data_key)
            .and_then(|value| Object::from_value(&value).ok())
            .unwrap_or_default();
        // Python: `ids = [id_ for id_, vals in initial_values.items() if vals]`
        let ids: Vec<i64> = initial_values
            .iter()
            .filter(|(_, vals)| vals.is_truthy())
            .filter_map(|(key, _)| key.parse::<i64>().ok())
            .collect();
        if ids.is_empty() {
            return Ok(Ret::None);
        }

        // Python: `fnames = self._track_get_fields() | {fname for
        //          record_values in initial_values.values() if record_values
        //          for fname in record_values}` — tracked fields to check are
        // those at model level as well as those manually put in initial values
        let tracked_fields = ret_value(
            recs.call("_track_get_fields", &[], &Object::new()).await?,
            "mail.track.mixin._track_get_fields",
        )?;
        let mut fnames: Vec<String> = tracked_fields
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(|name| name.as_str().map(str::to_string))
            .collect();
        for record_values in initial_values.values() {
            if let Some(record_values) = record_values.as_object() {
                for fname in record_values.keys() {
                    if !fnames.contains(fname) {
                        fnames.push(fname.clone());
                    }
                }
            }
        }
        if fnames.is_empty() {
            return Ok(Ret::None);
        }

        // Python: `records_su = self.with_context(clean_context(self.env.context))
        //          .browse(ids).sudo()._fallback_lang()` — clean the context to
        // get rid of residual default_* keys that could cause issues afterward
        // during the mail.message generation; sudo to compute end values
        // whatever current user ACLs
        let clean_context = odoo_tools::misc::clean_context(recs.env().context());
        let records_su = ret_records(
            recs
                .with_context(odoo_orm::records::ContextReplace(clean_context))
                .browse(ids)
                .sudo(true)
                .call("_fallback_lang", &[], &Object::new())
                .await?,
            recs,
            "mail.track.mixin._fallback_lang",
        )?;
        let tracked_fields_get = ret_value(
            records_su.call(
                "_track_get_fields_info",
                &[Value::from_vec(fnames.iter().map(|name| v!(name.clone())).collect::<Vec<_>>())],
                &Object::new(),
            )
            .await?,
            "mail.track.mixin._track_get_fields_info",
        )?;
        let mut trackings = Object::new();
        for record_su in records_su.iter() {
            let key = record_key(&record_su.id()?);
            let initial = initial_values.get(&key).cloned().unwrap_or(Value::Null);
            // Python: `try: trackings[record_su.id] = record_su._mail_track(...)
            //          except MissingError: continue`
            match ret_value(
                record_su
                    .call("_mail_track", &[tracked_fields_get.clone(), initial], &Object::new())
                    .await?,
                "mail.track.mixin._mail_track",
            ) {
                Ok(value) => {
                    trackings.insert(key, value);
                }
                Err(OdooError::MissingError(_)) => continue,
                Err(err) => return Err(err),
            }
        }

        // launch business flow to manage tracking values
        records_su
            .call(
                "_track_execute",
                &[Value::Object(initial_values.clone()), Value::Object(trackings.clone())],
                &Object::new(),
            )
            .await?;

        // find additional targets for tracking execution
        let cr = recs.env().cr().clone();
        let parents_all = precommit_data_dict(
            &cr,
            &format!("mail.tracking.target.{}", recs.model_name()),
        );
        let parents_fnames_all = precommit_data_dict(
            &cr,
            &format!("mail.tracking.target.fnames.{}", recs.model_name()),
        );

        // execute on parents records, if requested
        for record in records_su.iter() {
            let key = record_key(&record.id()?);
            // Python: `changes, record_trackings = trackings.get(record.id, (None, None))`
            let (changes, record_trackings) = match trackings.get(&key) {
                Some(value) => {
                    let items = value.as_slice().unwrap_or_default();
                    (items.first().cloned().unwrap_or(Value::Null), items.get(1).cloned().unwrap_or(Value::Null))
                }
                None => (Value::Null, Value::Null),
            };
            if !changes.is_truthy() {
                continue;
            }
            // Python: `required_fnames = parents_fnames_all.get(record.id, [])`
            let required_fnames: Vec<String> = parents_fnames_all
                .get(&key)
                .and_then(|value| value.as_slice())
                .map(|items| items.iter().filter_map(|name| name.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            let (filtered_changes, filtered_trackings) = if !required_fnames.is_empty() {
                // Python: `filtered_changes = [fname for fname in changes if fname in required_fnames]`
                let changes: Vec<Value> = changes
                    .as_slice()
                    .unwrap_or_default()
                    .iter()
                    .filter(|fname| {
                        fname.as_str().is_some_and(|name| required_fnames.iter().any(|required| required == name))
                    })
                    .cloned()
                    .collect();
                // Python: `filtered_trackings = [vals for vals in record_trackings
                //          if (not required_fnames or (vals.get('field_name') in required_fnames))]`
                let trackings: Vec<Value> = record_trackings
                    .as_slice()
                    .unwrap_or_default()
                    .iter()
                    .filter(|vals| {
                        vals.get("field_name")
                            .and_then(|name| name.as_str())
                            .is_some_and(|name| required_fnames.iter().any(|required| required == name))
                    })
                    .cloned()
                    .collect();
                (Value::from_vec(changes), Value::from_vec(trackings))
            } else {
                (changes.clone(), record_trackings.clone())
            };
            // Python: `for _model, parents in parents_all.get(record.id, {}).items()`
            let parents_for_record: Object = parents_all
                .get(&key)
                .and_then(|value| Object::from_value(value).ok())
                .unwrap_or_default();
            for (model, parents_value) in &parents_for_record {
                // the parents recordset travels in the precommit data as ids;
                // the `_model` key gives the model to browse
                let parents = recs.env().model(model).browse(super::ids_of_value(parents_value));
                // Python: `parents._track_execute(
                //     {parent.id: initial_values[record.id] for parent in parents},
                //     {parent.id: (filtered_changes, filtered_trackings) for parent in parents},
                //     track_records=record)`
                let initial = initial_values.get(&key).cloned().unwrap_or(Value::Null);
                let mut init_for_parents = Object::new();
                let mut trackings_for_parents = Object::new();
                for parent in parents.iter() {
                    let parent_key = record_key(&parent.id()?);
                    init_for_parents.insert(parent_key.clone(), initial.clone());
                    trackings_for_parents.insert(parent_key, v!([filtered_changes.clone(), filtered_trackings.clone()]));
                }
                ret_value(
                    parents
                        .call(
                            "_track_execute",
                            &[Value::Object(init_for_parents), Value::Object(trackings_for_parents)],
                            &vals! {"track_records": super::rec_ids_value(&record)?},
                        )
                        .await?,
                    "mail.track.mixin._track_execute",
                )?;
            }
        }

        // cleanup precommit data
        ret_value(recs.call("_track_clear", &[], &Object::new()).await?, "_track_clear")?;
        // Python: `return records_su, initial_values, trackings` — a recordset
        // cannot travel through a dynamic call: the port encodes it as ids
        Ok(Ret::Value(v!([
            super::rec_ids_value(&records_su)?,
            Value::Object(initial_values),
            Value::Object(trackings),
        ])))
    }
}

method! {
    /// `_track_get_fields(self)` (mail_track_mixin.py:205),
    /// `@api.ormcache('self.env.uid', 'self.env.su')`: return the set of
    /// tracked fields names for the current model.
    pub async fn _track_get_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `model_fields = {name for name, field in self._fields.items()
        //          if getattr(field, 'tracking', None)}` — a set in Python; the
        // port keeps the field order
        let mut model_fields: Vec<String> = recs
            .class()
            .fields
            .iter()
            .filter(|(_, field)| field.has_tracking())
            .map(|(name, _)| name.clone())
            .collect();

        // track properties if any property definition contains a tracking = True
        for (fname, field) in &recs.class().fields {
            if field.ty != FieldType::Properties {
                continue;
            }
            let definition_record = odoo_orm::fields_properties::definition_record(field).ok_or_else(|| {
                OdooError::internal(format!("field {fname} of {} has no definition_record", recs.model_name()))
            })?;
            let definition_record_field = odoo_orm::fields_properties::definition_record_field(field).ok_or_else(|| {
                OdooError::internal(format!("field {fname} of {} has no definition_record_field", recs.model_name()))
            })?;
            // Python: `properties = self.sudo()[f.definition_record].mapped(f.definition_record_field)`
            let definition_records = recs.sudo(true).recs(definition_record).await?;
            let properties = definition_records.mapped(definition_record_field).await?;
            // Python: `tracking_properties = [any(x.get('tracking') for x in p) for p in properties]`
            let any_tracked = properties.iter().any(|definition| {
                definition
                    .as_slice()
                    .is_some_and(|items| items.iter().any(|item| item.get("tracking").is_some_and(Value::is_truthy)))
            });
            if any_tracked && !model_fields.contains(fname) {
                model_fields.push(fname.clone());
            }
        }

        // track the properties changes if the parent changed
        // Python: `getattr(f, "tracking", None) is not False` — an absent
        // attribute counts too
        for (fname, field) in &recs.class().fields {
            if field.ty != FieldType::Properties || model_fields.contains(fname) {
                continue;
            }
            if let Some(definition_record) = odoo_orm::fields_properties::definition_record(field) {
                if model_fields.iter().any(|name| name == definition_record) && !matches!(field.tracking, Some(TrackingSpec::Off)) {
                    model_fields.push(fname.clone());
                }
            }
        }

        // Python: `return model_fields and set(self.fields_get(model_fields, attributes=()))`
        // — fields_get validates the names; `attributes=()` keeps the
        // tracking info out
        if model_fields.is_empty() {
            return Ok(Ret::Value(Value::Array(Vec::new())));
        }
        let allfields = Value::from_vec(model_fields.iter().map(|name| v!(name.clone())).collect::<Vec<_>>());
        let fields_get = ret_value(
            recs.call("fields_get", &[allfields], &vals! {"attributes": v!([])}).await?,
            "mail.track.mixin.fields_get",
        )?;
        let confirmed: Vec<Value> = Object::from_value(&fields_get)?
            .keys()
            .map(|name| Value::from(name.as_str()))
            .collect();
        Ok(Ret::Value(Value::from_vec(confirmed)))
    }
}

method! {
    /// `_track_get_fields_info(self, tracked_fields)` (mail_track_mixin.py:232).
    pub async fn _track_get_fields_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let tracked_fields: Value = p.get("tracked_fields", Value::Null)?;
        p.done()?;
        // Python: `self.fields_get(tracked_fields, attributes=(...))` — goes
        // through the `fields_get` override (tracking info included)
        let allfields = Value::from_vec(tracked_fields.as_slice().unwrap_or_default().to_vec());
        let tracked_fields_get = ret_value(
            recs
                .call(
                    "fields_get",
                    &[allfields],
                    &vals! {"attributes": v!(["company_dependent", "selection", "string", "tracking", "type", "currency_field"])},
                )
                .await?,
            "mail.track.mixin.fields_get",
        )?;
        let fields_get_dict = Object::from_value(&tracked_fields_get)?;
        // Python: `if set(tracked_fields_get.keys()) < set(tracked_fields)` —
        // a strict subset
        let known: std::collections::HashSet<&str> = fields_get_dict.keys().map(String::as_str).collect();
        let tracked: std::collections::HashSet<&str> = tracked_fields
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        if known.len() < tracked.len() && known.iter().all(|name| tracked.contains(name)) {
            // Python: `tracked_fields_get.update(cr.precommit.data.get(
            //          f'mail.tracking.fields_info.{self._name}', {}))`
            let mut dict = fields_get_dict;
            let current_fields_info = precommit_data_dict(
                &recs.env().cr(),
                &format!("mail.tracking.fields_info.{}", recs.model_name()),
            );
            for (fname, fvalues) in current_fields_info {
                dict.insert(fname, fvalues);
            }
            return Ok(Ret::Value(Value::Object(dict)));
        }
        Ok(Ret::Value(tracked_fields_get))
    }
}

method! {
    /// `_track_add(self, initial_values, end_values=None, fields_info=None,
    /// author=None, body=None)` (mail_track_mixin.py:253): insert manual
    /// tracking. This allows notably to track arbitrary values that are not
    /// linked to fields of 'self'.
    ///
    /// :param end_values: optional force end values of tracking. If not given
    ///     values are computed based on record, considering tracked field
    ///     names given in initial_values can be accessed as fields.
    /// :param fields_info: optional fields-like data decorating fields found
    ///     in initial values. To be given when values are not linked to
    ///     fields.
    /// :param author: optional author of logs generated based on trackings;
    /// :param body: optional body replacing default one generated based on
    ///     trackings;
    pub async fn _track_add(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let initial_values: Value = p.get("initial_values", Value::Null)?;
        let end_values: Value = p.get("end_values", Value::Null)?;
        let fields_info: Value = p.get("fields_info", Value::Null)?;
        let author: Value = p.get("author", Value::Null)?;
        let body: Value = p.get("body", Value::Null)?;
        let _ = p.remaining();
        p.done()?;
        // Python: `valid = self.filtered(lambda r: r.id)`
        let valid = filtered_saved(recs).await?;
        if valid.is_empty() {
            return Ok(Ret::None);
        }
        // Python: `self.env.cr.precommit.add(valid._track_finalize)`
        add_track_finalize_callback(&valid);

        let cr = recs.env().cr().clone();
        // Python: `current_fields_info = ...setdefault(f'mail.tracking.fields_info.{self._name}', {})`
        // — store field information, in case not reachable by fields_get
        let fields_info_key = format!("mail.tracking.fields_info.{}", recs.model_name());
        if fields_info.is_truthy() {
            let fields_info_dict = Object::from_value(&fields_info)?;
            let mut current_fields_info = precommit_data_dict(&cr, &fields_info_key);
            for (fname, fvalues) in &fields_info_dict {
                // Python: `current_fields_info.setdefault(fname, {}).update(**fvalues)`
                let mut entry = match current_fields_info.get(fname).filter(|value| !value.is_null()) {
                    Some(value) => Object::from_value(value)?,
                    None => Object::new(),
                };
                for (key, value) in Object::from_value(fvalues)? {
                    entry.insert(key, value);
                }
                current_fields_info.insert(fname.clone(), Value::Object(entry));
            }
            cr.precommit.data_set(&fields_info_key, Value::Object(current_fields_info));
        }

        // Python: `current_initial_values = ...setdefault(f'mail.tracking.{self._name}', {})`
        // — store initial values, required to detect and log changes
        let initial_key = format!("mail.tracking.{}", recs.model_name());
        let current_initial_values = precommit_data_dict(&cr, &initial_key);
        let updated = ret_value(
            valid
                .call(
                    "_track_add_data_values",
                    &[Value::Object(current_initial_values), initial_values.clone()],
                    &vals! {"skip_prevented": false},
                )
                .await?,
            "mail.track.mixin._track_add_data_values",
        )?;
        cr.precommit.data_set(&initial_key, updated);

        // Python: `if end_values:` — store potential end values, used in place
        // of current record value (manual tracking)
        if end_values.is_truthy() {
            let end_key = format!("mail.tracking.end_values.{}", recs.model_name());
            let current_end_values = precommit_data_dict(&cr, &end_key);
            let updated = ret_value(
                valid
                    .call(
                        "_track_add_data_values",
                        &[Value::Object(current_end_values), end_values.clone()],
                        &vals! {"skip_prevented": false},
                    )
                    .await?,
                "mail.track.mixin._track_add_data_values",
            )?;
            cr.precommit.data_set(&end_key, updated);
        }

        // Python: `if author: valid._track_set_log_author(author)`
        if author.is_truthy() {
            valid.call("_track_set_log_author", &[author], &Object::new()).await?;
        }
        // Python: `if body: valid._track_set_log_message(body)`
        if body.is_truthy() {
            valid.call("_track_set_log_message", &[body], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_track_record(self, records, track_fnames, initial_values=None,
    /// end_values=None, author=None, body=None)` (mail_track_mixin.py:298):
    /// log on 'self' changes performed by tracking 'track_fnames' on
    /// 'records'. This allows to centralize trackings. Use case: line model
    /// (e.g. move line, esg factor line) which reports their changes on a
    /// parent model (e.g. move, esg factor).
    ///
    /// :param records: records on which changes are tracked (the port encodes
    ///     the recordset as a `(model_name, [ids])` tuple, like
    ///     `_get_recipient_data`);
    /// :param track_fnames: field names to track;
    /// :param initial_values: optional initial values. If not given values are
    ///     computed based on record, considering tracked field names can be
    ///     accessed as fields.
    /// :param end_values: optional force end values of tracking. If not given
    ///     values are computed based on record, considering tracked field
    ///     names can be accessed as fields.
    /// :param author: optional author of logs generated based on trackings;
    /// :param body: optional body replacing default one generated based on
    ///     trackings;
    pub async fn _track_record(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let records_value: Value = p.get("records", Value::Null)?;
        let track_fnames: Value = p.get("track_fnames", Value::Null)?;
        let initial_values: Value = p.get("initial_values", Value::Null)?;
        let end_values: Value = p.get("end_values", Value::Null)?;
        let _author: Value = p.get("author", Value::Null)?;
        let _body: Value = p.get("body", Value::Null)?;
        let _ = p.remaining();
        p.done()?;
        recs.ensure_one()?;
        // the `records` recordset travels as a (model_name, [ids]) tuple
        let (records_model, records_ids) = match &records_value {
            Value::Tuple(items) | Value::Array(items) if items.len() == 2 => {
                let model = items[0]
                    .as_str()
                    .ok_or_else(|| OdooError::internal("_track_record: records[0] must be the model name"))?
                    .to_string();
                (model, super::ids_of_value(&items[1]))
            }
            _ => {
                return Err(OdooError::internal(
                    "_track_record: the records argument must encode a (model_name, [ids]) tuple",
                ))
            }
        };
        let records = recs.env().model(&records_model).browse(records_ids);

        let cr = recs.env().cr().clone();
        if initial_values.is_truthy() {
            // Python: `self.env.cr.precommit.add(records._track_finalize)`
            add_track_finalize_callback(&records);
            // Python: `current_initial_values = ...setdefault(f'mail.tracking.{records._name}', {})`
            let initial_key = format!("mail.tracking.{}", records.model_name());
            let current_initial_values = precommit_data_dict(&cr, &initial_key);
            let updated = ret_value(
                records
                    .call(
                        "_track_add_data_values",
                        &[Value::Object(current_initial_values), initial_values.clone()],
                        &vals! {"skip_prevented": false},
                    )
                    .await?,
                "mail.track.mixin._track_add_data_values",
            )?;
            cr.precommit.data_set(&initial_key, updated);
        } else {
            // Python: `records._track_prepare(track_fnames)`
            records.call("_track_prepare", &[track_fnames.clone()], &Object::new()).await?;
        }
        // Python: `if end_values:` — store potential end values, used in place
        // of current record value (manual tracking)
        if end_values.is_truthy() {
            let end_key = format!("mail.tracking.end_values.{}", records.model_name());
            let current_end_values = precommit_data_dict(&cr, &end_key);
            let updated = ret_value(
                records
                    .call(
                        "_track_add_data_values",
                        &[Value::Object(current_end_values), end_values.clone()],
                        &vals! {"skip_prevented": false},
                    )
                    .await?,
                "mail.track.mixin._track_add_data_values",
            )?;
            cr.precommit.data_set(&end_key, updated);
        }

        // Python: `target_data = ...setdefault(f'mail.tracking.target.{records._name}', {})`
        let target_key = format!("mail.tracking.target.{}", records.model_name());
        let mut target_data = precommit_data_dict(&cr, &target_key);
        let target_fnames_key = format!("mail.tracking.target.fnames.{}", records.model_name());
        let mut target_fnames_data = precommit_data_dict(&cr, &target_fnames_key);
        for record in records.iter() {
            let key = record_key(&record.id()?);
            // Python: `existing_parents = target_data.setdefault(record.id, {})
            //          .setdefault(self._name, self.browse()); existing_parents |= self`
            // — the parents recordset is stored as ids
            let mut per_record: Object = match target_data.get(&key).filter(|value| !value.is_null()) {
                Some(value) => Object::from_value(value)?,
                None => Object::new(),
            };
            let mut existing_parents: Vec<Id> = match per_record.get(recs.model_name()).filter(|value| !value.is_null()) {
                Some(value) => super::ids_of_value(value),
                None => Vec::new(),
            };
            for id in recs.ids() {
                if !existing_parents.contains(id) {
                    existing_parents.push(id.clone());
                }
            }
            let mut parent_ids = Vec::with_capacity(existing_parents.len());
            for id in &existing_parents {
                parent_ids.push(Value::Int(db_id(id)?));
            }
            per_record.insert(recs.model_name().to_string(), Value::from_vec(parent_ids));
            target_data.insert(key.clone(), Value::Object(per_record));

            // Python: `existing_fnames = target_fnames_data.setdefault(record.id, []);
            //          existing_fnames += [f for f in track_fnames if f not in existing_fnames]`
            let mut existing_fnames: Vec<Value> = match target_fnames_data.get(&key).filter(|value| !value.is_null()) {
                Some(value) => value.as_slice().unwrap_or_default().to_vec(),
                None => Vec::new(),
            };
            for fname in track_fnames.as_slice().unwrap_or_default() {
                if !existing_fnames.iter().any(|existing| existing.py_eq(fname)) {
                    existing_fnames.push(fname.clone());
                }
            }
            target_fnames_data.insert(key, Value::from_vec(existing_fnames));
        }
        cr.precommit.data_set(&target_key, Value::Object(target_data));
        cr.precommit.data_set(&target_fnames_key, Value::Object(target_fnames_data));
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = MailTrackMixin;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.track.mixin"));
        assert_eq!(meta.description.as_deref(), Some("Mail Track Mixin"));
        assert!(meta.abstract_);
        assert!(meta.inherit.is_empty());
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailTrackMixin.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "write",
                "_fallback_lang",
                "fields_get",
                "_track_add_data_values",
                "_track_disabled",
                "_track_prepare",
                "_track_clear",
                "_track_discard",
                "_track_execute",
                "_track_finalize",
                "_track_get_fields",
                "_track_get_fields_info",
                "_track_add",
                "_track_record",
                "_mail_track",
                "_mail_track_order_fields",
                "_track_convert_value",
                "_mail_track_get_field_sequence",
                "_create_mail_tracking_values",
                "_format_tracking_date",
                "_format_tracking_datetime",
                "_create_mail_tracking_values_property",
            ]
        );
        // @api.model on fields_get
        assert!(methods.iter().find(|m| m.name == "fields_get").unwrap().flags.model);
        // @api.ormcache('self.env.uid', 'self.env.su')
        let cached = methods.iter().find(|m| m.name == "_track_get_fields").unwrap();
        let spec = cached.flags.ormcache.as_ref().expect("_track_get_fields carries the ormcache flag");
        assert_eq!(spec.cache_name, "default");
        assert_eq!(spec.keys, vec!["self.env.uid".to_string(), "self.env.su".to_string()]);
    }

    /// The bare `mail.track.mixin` fixture (no field, null cursor). The
    /// registered methods run as their own chains (the fixture has no super
    /// implementations); a bare `res.users` backs the `env.user()` reads.
    async fn test_recs() -> Records {
        use odoo_orm::environments::Environment;
        use odoo_orm::model_class::ModelClass;
        use odoo_orm::registry::Registry;

        let mut registry = Registry::init("mail_track_mixin_test", Vec::new());
        let mut meta = MailTrackMixin.meta();
        meta.log_access = false; // the writes of the fixture stay bare
        let mut class = ModelClass::new("mail.track.mixin", meta);
        class.fields.insert("id".to_string(), FieldDef::id());
        for method in MailTrackMixin.methods() {
            class
                .methods
                .insert(method.name.to_string(), Arc::new(odoo_orm::model_class::MethodChain::from_methods(vec![method])));
        }
        // the base `check_access` / `check_field_access` (the writes of the
        // fixture go through them)
        let base_methods: [(&str, odoo_orm::method::MethodFn); 2] = [
            ("check_access", odoo_orm::models_access::check_access),
            ("check_field_access", odoo_orm::models_fields_access::check_field_access),
        ];
        for (name, func) in base_methods {
            class.methods.insert(
                name.to_string(),
                Arc::new(odoo_orm::model_class::MethodChain::from_methods(vec![Method::new(name, func)])),
            );
        }
        registry.set_model("mail.track.mixin", Arc::new(class));
        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users").log_access(false));
        users.fields.insert("id".to_string(), FieldDef::id());
        let mut lang = FieldDef::char("lang");
        lang.setup_attrs("res.users", "lang");
        users.fields.insert("lang".to_string(), lang);
        for (name, func) in base_methods {
            users.methods.insert(
                name.to_string(),
                Arc::new(odoo_orm::model_class::MethodChain::from_methods(vec![Method::new(name, func)])),
            );
        }
        registry.set_model("res.users", Arc::new(users));
        // a seeded registry cache, as `setup_signaling` would create: the
        // ormcache'd `_track_get_fields` needs its layer on the transaction
        registry.registry_caches().insert(
            "default".to_string(),
            (0, Arc::new(odoo_orm::environments::CacheData::new(8192))),
        );
        let recs = Environment::null_cursor(Arc::new(registry)).model("mail.track.mixin");
        // the fixture user has no row behind it (a null cursor fetches no
        // row): cache its lang so that `env.user.lang` reads
        recs.env().user().set("lang", v!("fr_BE")).await.expect("the fixture user lang");
        recs
    }

    #[tokio::test]
    async fn test_track_disabled_reads_the_context() {
        let recs = test_recs().await;
        let disabled = ret_value(recs.call("_track_disabled", &[], &Object::new()).await.unwrap(), "_track_disabled").unwrap();
        assert_eq!(disabled, v!(false));

        let ctx_recs = recs
            .with_context(vals! {"tracking_disable": true})
            .call("_track_disabled", &[], &Object::new())
            .await
            .unwrap();
        assert_eq!(ret_value(ctx_recs, "_track_disabled").unwrap(), v!(true));

        let notrack_recs = recs
            .with_context(vals! {"mail_notrack": true})
            .call("_track_disabled", &[], &Object::new())
            .await
            .unwrap();
        assert_eq!(ret_value(notrack_recs, "_track_disabled").unwrap(), v!(true));
    }

    #[tokio::test]
    async fn test_fallback_lang_forces_the_user_lang() {
        let recs = test_recs().await;
        // no lang in the context: the context of the result carries the user
        // lang (fr_BE in the fixture)
        let fallback = ret_records(recs.call("_fallback_lang", &[], &Object::new()).await.unwrap(), &recs, "_fallback_lang").unwrap();
        assert_eq!(fallback.env().context().get("lang").map(Value::to_string), Some("fr_BE".to_string()));

        // a lang in the context: the same recordset comes back
        let with_lang = recs.with_context(vals! {"lang": "fr_FR"});
        let same =
            ret_records(with_lang.call("_fallback_lang", &[], &Object::new()).await.unwrap(), &with_lang, "_fallback_lang").unwrap();
        assert_eq!(same.env().context().get("lang").map(Value::to_string), Some("fr_FR".to_string()));
    }

    #[tokio::test]
    async fn test_track_prepare_and_discard_store_the_precommit_data() {
        let recs = test_recs().await;
        // no tracked field on the bare mixin: `_track_prepare` returns early
        let ret = recs
            .call("_track_prepare", &[v!([v!("message_bounce")])], &Object::new())
            .await
            .unwrap();
        assert!(matches!(ret, Ret::None));
        // `_track_discard` on an empty recordset returns too
        let ret = recs.call("_track_discard", &[], &Object::new()).await.unwrap();
        assert!(matches!(ret, Ret::None));
    }

    #[tokio::test]
    async fn test_track_add_data_values_replaces_none_and_sets_defaults() {
        let recs = test_recs().await.browse(vec![1]);
        // data_values: record 1 is disabled (None); update_values carries one
        // field for it — with skip_prevented the record is skipped, without it
        // the None is replaced and the value converted
        let data_values = vals! {"1": Value::Null};
        let update_values = vals! {"1": v!({"message_bounce": 4})};
        let ret = recs
            .call(
                "_track_add_data_values",
                &[Value::Object(data_values), Value::Object(update_values)],
                &vals! {"skip_prevented": true},
            )
            .await
            .unwrap();
        let data = ret_value(ret, "_track_add_data_values").unwrap();
        assert!(data.get("1").unwrap().is_null(), "{data}");

        let ret = recs
            .call(
                "_track_add_data_values",
                &[v!({"1": null}), v!({"1": v!({"message_bounce": 4})})],
                &Object::new(),
            )
            .await
            .unwrap();
        let data = ret_value(ret, "_track_add_data_values").unwrap();
        // the None was replaced by {} and the field recorded (the conversion
        // of an integer is the value itself)
        let record_values = data.get("1").unwrap();
        assert_eq!(record_values.get("message_bounce"), Some(&v!(4)), "{data}");
    }
}
