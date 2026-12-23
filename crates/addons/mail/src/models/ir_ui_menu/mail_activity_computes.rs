//! Port of the compute methods of `MailActivity`
//! (`odoo/addons/mail/models/mail_activity.py`, unit mail-mdl-ir_ui_menu):
//! `_compute_date_done`, `_compute_res_name`, `_compute_state`,
//! `_compute_phone`, `_get_phone_numbers_by_activity`,
//! `_get_phone_number_from_record`, `_compute_can_write`,
//! `_compute_date_deadline`, `_compute_note`, `_compute_summary`,
//! `_compute_user_id`, `_compute_role_id` and `_compute_display_name`.

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::Ret;
use odoo_orm::prelude::*;

method! {
    /// `_compute_date_done(self)` (mail_activity.py:171),
    /// `@api.depends('active')`: keep the earliest archive date if multi
    /// archive.
    pub async fn _compute_date_done(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // unarchived = self.filtered('active')
        let unarchived = recs.filtered_field("active").await?;
        unarchived.set("date_done", Value::Bool(false)).await?;
        // toupdate = (self - unarchived).filtered(lambda act: not act.date_done)
        let toupdate = recs
            .difference(&unarchived)?
            .filtered(|act| {
                Box::pin(async move { Ok(!act.get("date_done").await?.is_truthy()) })
            })
            .await?;
        // toupdate.date_done = fields.Datetime.now()
        toupdate.set("date_done", Value::Datetime(odoo_orm::fields_temporal::datetime_now())).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_res_name(self)` (mail_activity.py:179),
    /// `@api.depends('res_model', 'res_id')`.
    pub async fn _compute_res_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // free = self.filtered(lambda a: not a.res_model or not a.res_id)
        let free = recs
            .filtered(|a| {
                Box::pin(async move {
                    let res_model = a.get("res_model").await?;
                    let res_id = a.get("res_id").await?;
                    Ok(!res_model.is_truthy() || !res_id.is_truthy())
                })
            })
            .await?;
        free.set("res_name", Value::Bool(false)).await?;
        for activity in recs.difference(&free)?.iter() {
            // activity.res_name = activity.res_model and
            //     self.env[activity.res_model].browse(activity.res_id).display_name
            let res_model = activity.get("res_model").await?;
            let res_name = if res_model.is_truthy() {
                let Some(model_name) = res_model.as_str() else {
                    return Err(OdooError::internal("_compute_res_name: res_model is not a string"));
                };
                let res_id = activity.get("res_id").await?;
                let record = recs.env().try_model(model_name)?.browse(super::ids_of_value(&res_id));
                record.get("display_name").await?
            } else {
                res_model
            };
            activity.set("res_name", res_name).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_state(self)` (mail_activity.py:187),
    /// `@api.depends('active', 'date_deadline')`.
    pub async fn _compute_state(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // for record in self.filtered(lambda activity: activity.date_deadline):
        let with_deadline = recs
            .filtered(|activity| {
                Box::pin(async move { Ok(activity.get("date_deadline").await?.is_truthy()) })
            })
            .await?;
        for record in with_deadline.iter() {
            let tz = record.get("user_tz").await?;
            let date_deadline = record.get("date_deadline").await?;
            // record.state = 'done' if not record.active else
            //     self._compute_state_from_date(date_deadline, tz)
            let state = if !record.get("active").await?.is_truthy() {
                v!("done")
            } else {
                super::mail_activity::compute_state_from_date(recs, &date_deadline, &tz).await?
            };
            record.set("state", state).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_phone(self)` (mail_activity.py:194),
    /// `@api.depends('res_model', 'res_id', 'activity_type_id')`.
    pub async fn _compute_phone(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // call_activities = self.filtered(lambda activity: activity.id and activity.res_model
        //     and activity.res_id and activity.activity_category == 'phonecall')
        let call_activities = recs
            .filtered(|activity| {
                Box::pin(async move {
                    let id = activity.id()?;
                    let category = activity.get("activity_category").await?;
                    Ok(id.is_truthy()
                        && activity.get("res_model").await?.is_truthy()
                        && activity.get("res_id").await?.is_truthy()
                        && category.py_eq(&v!("phonecall")))
                })
            })
            .await?;
        // (self - call_activities).phone = False
        recs.difference(&call_activities)?.set("phone", Value::Bool(false)).await?;
        // phone_numbers_by_activity = call_activities._get_phone_numbers_by_activity()
        let phone_numbers_by_activity = get_phone_numbers_by_activity(&call_activities).await?;
        for activity in call_activities.iter() {
            // activity.phone = phone_numbers_by_activity.get(activity, False)
            let activity_id = activity.id()?;
            let phone = phone_numbers_by_activity
                .iter()
                .find(|(id, _)| id == &activity_id)
                .map(|(_, phone)| phone.clone())
                .unwrap_or(Value::Bool(false));
            activity.set("phone", phone).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_phone_numbers_by_activity(self)` (mail_activity.py:206): batch
    /// compute the phone numbers associated with the activities.
    ///
    /// :return: phone number for each activity (obtained from the related
    ///     record itself or from its related partner)
    ///
    /// The registered form: a list of `[activity_id, phone]` pairs (Python
    /// keys the dict by the activity recordset).
    pub async fn _get_phone_numbers_by_activity(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let phone_numbers_by_activity = get_phone_numbers_by_activity(recs).await?;
        let rows = phone_numbers_by_activity
            .into_iter()
            .map(|(id, phone)| v!([id.to_value(), phone]))
            .collect::<Vec<_>>();
        Ok(Ret::Value(Value::from_vec(rows)))
    }
}

/// The body of `_get_phone_numbers_by_activity` (mail_activity.py:206), keyed
/// by the activity id (Python keys the dict by the activity recordset).
pub(crate) async fn get_phone_numbers_by_activity(recs: &Records) -> OdooResult<Vec<(Id, Value)>> {
    // phone_numbers_by_activity = {}
    let mut phone_numbers_by_activity: Vec<(Id, Value)> = Vec::new();
    // data_by_model = self.filtered("res_model")._classify_by_model()
    let data_by_model = super::mail_activity::classify_by_model(&recs.filtered_field("res_model").await?).await?;
    for (model, data) in data_by_model {
        // if model not in self.env: continue
        if !recs.env().contains_model(&model) {
            continue;
        }
        // records = self.env[model].browse(data["record_ids"])
        let records = recs
            .env()
            .model(&model)
            .browse(data.record_ids.iter().map(|id| Id::Db(*id)).collect::<Vec<_>>());
        // for record, activity in zip(records, data["activities"]):
        for (record, activity) in records.iter().zip(data.activities.iter()) {
            // try:
            //     phone = self._get_phone_number_from_record(record)
            //     if not phone: ... recipient = next(iter(...), self.env["res.partner"])
            // except MissingError:
            //     phone = False
            let phone: OdooResult<Value> = async {
                let mut phone = phone_number_from_record(recs, &record).await?;
                if !phone.is_truthy() {
                    let recipient = mail_get_first_partner(recs, &record).await?;
                    if !recipient.is_empty() {
                        phone = phone_number_from_record(recs, &recipient).await?;
                    }
                }
                Ok(phone)
            }
            .await;
            let phone = match phone {
                Ok(phone) => phone,
                // cascade-deleted records might make this crash, be defensive
                Err(err) if err.exception_type() == "MissingError" => Value::Bool(false),
                Err(err) => return Err(err),
            };
            phone_numbers_by_activity.push((activity.id()?, phone));
        }
    }
    Ok(phone_numbers_by_activity)
}

/// `_get_phone_number_from_record(record)` (mail_activity.py:233): hook for
/// phone modules to find the phone number of ``record``.
async fn phone_number_from_record(_recs: &Records, record: &Records) -> OdooResult<Value> {
    // return record.phone if "phone" in record else False
    if record.class().field("phone").is_some() {
        Ok(record.get("phone").await?)
    } else {
        Ok(Value::Bool(false))
    }
}

method! {
    /// `_get_phone_number_from_record(record)` (mail_activity.py:233): the
    /// registered form (the record travels as `[model, [ids]]`, contract §13).
    pub async fn _get_phone_number_from_record(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let arg = args.first().unwrap_or(&Value::Null);
        let record = super::records_of_value(recs.env(), arg)?.unwrap_or_else(|| recs.model("mail.activity"));
        Ok(Ret::Value(phone_number_from_record(recs, &record).await?))
    }
}

/// `recipient = next(iter(record._mail_get_partners(introspect_fields=True)
/// [record.id]), self.env["res.partner"])`: the first partner of the record,
/// or an empty `res.partner` recordset.
///
/// The `_mail_get_partners` result is a dynamic call value; its entries may
/// be ids or `[model, [ids]]` pairs (contract §13), both decode here.
async fn mail_get_first_partner(recs: &Records, record: &Records) -> OdooResult<Records> {
    let ret = record.call("_mail_get_partners", &[], &vals! {"introspect_fields": true}).await?;
    let partners_by_id = super::ret_value(ret, "_mail_get_partners")?;
    let record_id = record.id()?;
    // the Python dict is keyed by record.id; the port keys it by the id string
    let key = record_id.as_i64().map(|id| id.to_string());
    let Some(partners) = key.and_then(|key| partners_by_id.get(&key)) else {
        return Ok(recs.model("res.partner"));
    };
    for partner in partners.as_slice().unwrap_or_default() {
        if let Some(partner_recs) = super::records_of_value(recs.env(), partner)? {
            if !partner_recs.is_empty() {
                return Ok(partner_recs);
            }
        } else if partner.is_truthy() {
            return Ok(recs.model("res.partner").browse(super::ids_of_value(partner)));
        }
    }
    Ok(recs.model("res.partner"))
}

method! {
    /// `_compute_can_write(self)` (mail_activity.py:253),
    /// `@api.depends('res_model', 'res_id', 'user_id')`.
    pub async fn _compute_can_write(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // valid_records = self._filtered_access('write')
        let ret = recs.call("_filtered_access", &[v!("write")], &Object::new()).await?;
        let valid_records = super::ret_records(ret, "_filtered_access")?;
        let valid_ids: Vec<Id> = valid_records.ids().to_vec();
        // for record in self: record.can_write = record in valid_records
        for record in recs.iter() {
            let can_write = valid_ids.contains(&record.id()?);
            record.set("can_write", Value::Bool(can_write)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_date_deadline(self)` (mail_activity.py:259),
    /// `@api.depends('activity_type_id')`.
    pub async fn _compute_date_deadline(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for activity in recs.iter() {
            let activity_type = activity.recs("activity_type_id").await?;
            // if activity.activity_type_id.delay_count:
            if activity_type.get("delay_count").await?.is_truthy() {
                // activity.date_deadline = activity.activity_type_id._get_date_deadline()
                let ret = activity_type.call("_get_date_deadline", &[], &Object::new()).await?;
                activity.set("date_deadline", super::ret_value(ret, "_get_date_deadline")?).await?;
            } else if !activity.get("date_deadline").await?.is_truthy() {
                // activity.date_deadline = fields.Date.context_today(activity)
                let today = odoo_orm::fields_temporal::date_context_today(&activity, None).await?;
                activity.set("date_deadline", Value::Date(today)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_note(self)` (mail_activity.py:267), `@api.depends('activity_type_id')`.
    pub async fn _compute_note(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // for activity in self.filtered(lambda a: a.activity_type_id.default_note):
        let with_default_note = recs
            .filtered(|a| {
                Box::pin(async move {
                    let activity_type = a.recs("activity_type_id").await?;
                    Ok(activity_type.get("default_note").await?.is_truthy())
                })
            })
            .await?;
        for activity in with_default_note.iter() {
            // activity.note = activity.activity_type_id.default_note
            let default_note = activity.recs("activity_type_id").await?.get("default_note").await?;
            activity.set("note", default_note).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_summary(self)` (mail_activity.py:272), `@api.depends('activity_type_id')`.
    pub async fn _compute_summary(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for activity in recs.iter() {
            let activity_type = activity.recs("activity_type_id").await?;
            let type_summary = activity_type.get("summary").await?;
            // if activity.activity_type_id.summary:
            if type_summary.is_truthy() {
                activity.set("summary", type_summary).await?;
            } else if !activity.get("summary").await?.is_truthy() {
                // activity.summary = activity.activity_type_id.name
                activity.set("summary", activity_type.get("name").await?).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_user_id(self)` (mail_activity.py:280), `@api.depends('activity_type_id')`.
    pub async fn _compute_user_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for activity in recs.iter() {
            let activity_type = activity.recs("activity_type_id").await?;
            let default_user_id = activity_type.get("default_user_id").await?;
            let default_role_id = activity_type.get("default_role_id").await?;
            // if activity.activity_type_id.default_user_id or activity.activity_type_id.default_role_id:
            //     activity.user_id = activity.activity_type_id.default_user_id
            if default_user_id.is_truthy() || default_role_id.is_truthy() {
                activity.set("user_id", default_user_id).await?;
            } else if !activity.get("user_id").await?.is_truthy() && !activity.get("role_id").await?.is_truthy() {
                // activity.user_id = self.env.user
                let user = recs.env().user();
                activity
                    .set(
                        "user_id",
                        user.ids().first().map(Id::to_value).unwrap_or(Value::Bool(false)),
                    )
                    .await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_role_id(self)` (mail_activity.py:288), `@api.depends('activity_type_id')`.
    pub async fn _compute_role_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for activity in recs.iter() {
            let activity_type = activity.recs("activity_type_id").await?;
            let default_user_id = activity_type.get("default_user_id").await?;
            let default_role_id = activity_type.get("default_role_id").await?;
            // if activity.activity_type_id.default_user_id or activity.activity_type_id.default_role_id:
            //     activity.role_id = activity.activity_type_id.default_role_id
            if default_user_id.is_truthy() || default_role_id.is_truthy() {
                activity.set("role_id", default_role_id).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_name(self)` (mail_activity.py:610),
    /// `@api.depends('summary', 'activity_type_id')`.
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            // name = record.summary or record.activity_type_id.display_name
            let summary = record.get("summary").await?;
            let name = if summary.is_truthy() {
                summary
            } else {
                record.recs("activity_type_id").await?.get("display_name").await?
            };
            record.set("display_name", name).await?;
        }
        Ok(Ret::None)
    }
}
