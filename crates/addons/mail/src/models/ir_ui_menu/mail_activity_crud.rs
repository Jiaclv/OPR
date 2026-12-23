//! Port of the ORM overrides of `MailActivity`
//! (`odoo/addons/mail/models/mail_activity.py`, unit mail-mdl-ir_ui_menu):
//! `default_get`, `create`, `write` and `unlink`.

use std::collections::BTreeSet;

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::Ret;
use odoo_orm::prelude::*;

method! {
    /// `default_get(fields_list)` (mail_activity.py:40), `@api.model`.
    pub async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_names: Vec<String> = p.get("fields_list", Vec::new())?;
        let (extra_args, extra_kwargs) = p.remaining();
        if !extra_args.is_empty() {
            return Err(OdooError::internal("default_get() takes no extra positional argument"));
        }
        if !extra_kwargs.is_empty() {
            return Err(OdooError::internal("default_get() got unexpected keyword arguments"));
        }
        // res = super().default_get(fields)
        let ret = cx.call_super(recs, args, kwargs).await?;
        let mut res = match ret {
            Ret::Value(value) => value.as_object().cloned().unwrap_or_default(),
            Ret::None => Object::new(),
            Ret::Records(_) => {
                return Err(OdooError::internal("default_get did not return a value"));
            }
        };
        // if 'res_model_id' in fields and res.get('res_model'):
        if field_names.iter().any(|name| name == "res_model_id")
            && res.get("res_model").is_some_and(Value::is_truthy)
        {
            // res['res_model_id'] = self.env['ir.model']._get(res['res_model']).id
            let res_model = res.get("res_model").cloned().unwrap_or(Value::Null);
            let ret = recs.model("ir.model").call("_get", &[res_model], &Object::new()).await?;
            let model = super::ret_records(ret, "ir.model._get")?;
            res.insert("res_model_id".to_string(), model.id()?.to_value());
        }
        Ok(Ret::Value(Value::Object(res)))
    }
}

/// The per-user count of todo activities (`get_user_todo_activity_count`,
/// mail_activity.py:391).
async fn todo_activity_count(recs: &Records, timestamp: &Value) -> OdooResult<Vec<(Records, i64)>> {
    let counts = super::mail_activity::todo_activities_by_user(recs, Some(timestamp)).await?;
    Ok(counts
        .into_iter()
        .map(|(user, user_activities)| (user, user_activities.len() as i64))
        .collect())
}

method! {
    /// `create(vals_list)` (mail_activity.py:352), `@api.model_create_multi`.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let (vals_list, vals_kwargs) = p.remaining();
        if !vals_kwargs.is_empty() {
            return Err(OdooError::internal("create() got unexpected keyword arguments"));
        }
        let _ = vals_list;
        // activities = super(MailActivity, self).create(vals_list)
        let ret = cx.call_super(recs, args, kwargs).await?;
        let activities = super::ret_records(ret, "create")?;

        // find partners related to responsible users, separate readable from unreadable
        // if any(user != self.env.user for user in activities.user_id):
        let user_recs = activities.mapped_recs("user_id").await?;
        let env_user = recs.env().user();
        let some_other_user = user_recs.iter().any(|user| user.ids() != env_user.ids());
        let readable_user_partners = if some_other_user {
            // user_partners = activities.user_id.partner_id
            // readable_user_partners = user_partners._filtered_access('read')
            let user_partners = user_recs.recs("partner_id").await?;
            let ret = user_partners.call("_filtered_access", &[v!("read")], &Object::new()).await?;
            super::ret_records(ret, "_filtered_access")?
        } else {
            // readable_user_partners = self.env.user.partner_id
            env_user.recs("partner_id").await?
        };
        let readable_partner_ids: Vec<Id> = readable_user_partners.ids().to_vec();

        // when creating activities for other: send a notification to assigned user;
        // if self.env.context.get('mail_activity_quick_update'):
        let activities_to_notify = if recs.env().context().get("mail_activity_quick_update").is_some_and(Value::is_truthy) {
            recs.model("mail.activity")
        } else {
            // activities_to_notify = activities.filtered(lambda act: act.user_id != self.env.user)
            activities
                .filtered(|act| {
                    let env_user_ids = env_user.ids().to_vec();
                    Box::pin(async move {
                        let user = act.recs("user_id").await?;
                        Ok(user.ids() != env_user_ids.as_slice())
                    })
                })
                .await?
        };
        // if activities_to_notify:
        if !activities_to_notify.is_empty() {
            // to_sudo = activities_to_notify.filtered(
            //     lambda act: act.user_id.partner_id not in readable_user_partners)
            let to_sudo = activities_to_notify
                .filtered(|act| {
                    let readable_partner_ids = readable_partner_ids.clone();
                    Box::pin(async move {
                        let partner = act.recs("user_id").await?.recs("partner_id").await?;
                        Ok(!partner.ids().iter().any(|id| readable_partner_ids.contains(id)))
                    })
                })
                .await?;
            let other = activities_to_notify.difference(&to_sudo)?;
            to_sudo.sudo(true).call("action_notify", &[], &Object::new()).await?;
            other.call("action_notify", &[], &Object::new()).await?;
        }

        // subscribe (batch by model and user to speedup)
        // for model, activity_data in activities.filtered('res_model')._classify_by_model().items():
        let classified = super::mail_activity::classify_by_model(&activities.filtered_field("res_model").await?).await?;
        for (model, activity_data) in classified {
            // per_user = defaultdict(set)
            let mut per_user: Vec<(Id, BTreeSet<i64>)> = Vec::new();
            // for activity in activity_data['activities'].filtered(lambda act: act.user_id):
            let with_user = activity_data.activities.filtered_field("user_id").await?;
            for activity in with_user.iter() {
                let user_id = activity.recs("user_id").await?.id()?;
                let res_id = activity.get("res_id").await?.as_i64().unwrap_or(0);
                let entry = per_user.iter_mut().find(|(id, _)| id == &user_id);
                match entry {
                    Some((_, res_ids)) => {
                        res_ids.insert(res_id);
                    }
                    None => per_user.push((user_id, BTreeSet::from([res_id]))),
                }
            }
            // for user, res_ids in per_user.items():
            for (user_id, res_ids) in per_user {
                // pids = user.partner_id.ids if user.partner_id in readable_user_partners
                //        else user.sudo().partner_id.ids
                let user = recs.model("res.users").browse(vec![user_id]);
                let partner = user.recs("partner_id").await?;
                let pids = if partner.ids().iter().any(|id| readable_partner_ids.contains(id)) {
                    partner.ids().to_vec()
                } else {
                    user.sudo(true).recs("partner_id").await?.ids().to_vec()
                };
                // self.env[model].browse(res_ids).message_subscribe(partner_ids=pids)
                recs.env()
                    .model(&model)
                    .browse(res_ids.into_iter().filter(|id| *id != 0).map(Id::Db).collect::<Vec<_>>())
                    .call(
                        "message_subscribe",
                        &[],
                        &vals! {"partner_ids": Value::from_vec(pids.iter().map(Id::to_value).collect::<Vec<_>>())},
                    )
                    .await?;
            }
        }

        // send notifications about activity creation
        // for user, user_activities in activities._get_todo_activities_by_user().items():
        for (user, user_activities) in super::mail_activity::todo_activities_by_user(&activities, None).await? {
            if !user_activities.is_empty() {
                // user._bus_send("mail.activity/updated", {...})
                user.call(
                    "_bus_send",
                    &[v!("mail.activity/updated"), v!({"activity_created": true, "count_diff": user_activities.len()})],
                    &Object::new(),
                )
                .await?;
            }
        }
        Ok(Ret::Records(activities))
    }
}

method! {
    /// `write(vals)` (mail_activity.py:388).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        let (extra_args, extra_kwargs) = p.remaining();
        if !extra_args.is_empty() {
            return Err(OdooError::internal("write() takes no extra positional argument"));
        }
        if !extra_kwargs.is_empty() {
            return Err(OdooError::internal("write() got unexpected keyword arguments"));
        }
        // timestamp = fields.Datetime.now()
        let timestamp = Value::Datetime(odoo_orm::fields_temporal::datetime_now());

        // if 'date_deadline' in vals or 'active' in vals or 'user_id' in vals:
        let tracked = ["date_deadline", "active", "user_id"]
            .iter()
            .any(|name| vals.contains_key(*name));
        let original_user_todo_activity_count = if tracked {
            Some(todo_activity_count(recs, &timestamp).await?)
        } else {
            None
        };

        // new_user_activities = self.env['mail.activity']
        let mut new_user_activities = recs.model("mail.activity");
        let vals_user_id = vals.get("user_id").cloned().unwrap_or(Value::Null);
        // if vals.get('user_id'):
        if vals_user_id.is_truthy() {
            // new_user_activities = self.filtered(lambda activity: activity.user_id.id != vals.get('user_id'))
            new_user_activities = recs
                .filtered(|activity| {
                    let vals_user_id = vals_user_id.clone();
                    Box::pin(async move {
                        let user_id = activity.recs("user_id").await?.id()?;
                        Ok(!user_id.to_value().py_eq(&vals_user_id))
                    })
                })
                .await?;
        }

        // res = super().write(vals)
        let res = cx.call_super(recs, args, kwargs).await?;

        // notify new responsibles
        // if vals.get('user_id'):
        if vals_user_id.is_truthy() {
            // if vals['user_id'] != self.env.uid:
            if !vals_user_id.py_eq(&Value::from(recs.env().uid())) {
                // if not self.env.context.get('mail_activity_quick_update', False):
                if !recs.env().context().get("mail_activity_quick_update").is_some_and(Value::is_truthy) {
                    new_user_activities.call("action_notify", &[], &Object::new()).await?;
                }
            }
            // new_user = self.env['res.users'].browse(vals['user_id'])
            let new_user = recs.model("res.users").browse(super::ids_of_value(&vals_user_id));
            // for res_model, model_activities in new_user_activities.filtered(
            //     lambda activity: activity.res_model and activity.res_id
            // ).grouped('res_model').items():
            let linked = new_user_activities
                .filtered(|activity| {
                    Box::pin(async move {
                        Ok(activity.get("res_model").await?.is_truthy() && activity.get("res_id").await?.is_truthy())
                    })
                })
                .await?;
            for (_key, (_res_model, model_activities)) in linked.grouped_field("res_model").await? {
                // res_ids = OrderedSet(id_ for id_ in model_activities.mapped('res_id') if id_)
                let mut res_ids: Vec<i64> = Vec::new();
                for id_ in model_activities.mapped("res_id").await? {
                    if let Some(id) = id_.as_i64().filter(|id| *id != 0) {
                        if !res_ids.contains(&id) {
                            res_ids.push(id);
                        }
                    }
                }
                // self.env[res_model].browse(res_ids).message_subscribe(
                //     partner_ids=new_user.partner_id.ids)
                let new_user_partner_ids = new_user.recs("partner_id").await?.ids().to_vec();
                recs.env()
                    .model(_res_model.as_str().unwrap_or_default())
                    .browse(res_ids.into_iter().map(Id::Db).collect::<Vec<_>>())
                    .call(
                        "message_subscribe",
                        &[],
                        &vals! {"partner_ids": Value::from_vec(
                            new_user_partner_ids.iter().map(Id::to_value).collect::<Vec<_>>(),
                        )},
                    )
                    .await?;
            }
        }

        // update activity counter
        // if original_user_todo_activity_count is not None:
        if let Some(original_user_todo_activity_count) = original_user_todo_activity_count {
            let new_user_todo_activity_count = todo_activity_count(recs, &timestamp).await?;
            // users = new_user_todo_activity_count.keys() | original_user_todo_activity_count.keys()
            //   sorted by id to ensure deterministic order (Python sorts by `user.id`)
            let mut users: Vec<(Id, Records, i64, i64)> = Vec::new(); // (id, user, new count, old count)
            for (user, count) in &new_user_todo_activity_count {
                let id = user.id()?;
                users.push((id, user.clone(), *count, 0));
            }
            for (user, count) in &original_user_todo_activity_count {
                let id = user.id()?;
                match users.iter_mut().find(|(existing, _, _, _)| existing == &id) {
                    Some((_, _, _, old)) => *old = *count,
                    None => users.push((id, user.clone(), 0, *count)),
                }
            }
            users.sort_by_key(|(id, _, _, _)| id.as_i64().unwrap_or(0));
            for (_, user, new_count, old_count) in users {
                let count_diff = new_count - old_count;
                if count_diff > 0 {
                    user.call(
                        "_bus_send",
                        &[v!("mail.activity/updated"), v!({"activity_created": true, "count_diff": count_diff})],
                        &Object::new(),
                    )
                    .await?;
                } else if count_diff < 0 {
                    user.call(
                        "_bus_send",
                        &[v!("mail.activity/updated"), v!({"activity_deleted": true, "count_diff": count_diff})],
                        &Object::new(),
                    )
                    .await?;
                }
            }
        }
        Ok(res)
    }
}

method! {
    /// `unlink(self)` (mail_activity.py:433).
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // for user, user_activities in self._get_todo_activities_by_user().items():
        for (user, user_activities) in super::mail_activity::todo_activities_by_user(recs, None).await? {
            if !user_activities.is_empty() {
                // user._bus_send("mail.activity/updated", {"activity_deleted": True, "count_diff": -len(...)})
                user.call(
                    "_bus_send",
                    &[v!("mail.activity/updated"), v!({"activity_deleted": true, "count_diff": -(user_activities.len() as i64)})],
                    &Object::new(),
                )
                .await?;
            }
        }
        // return super().unlink()
        cx.call_super(recs, args, kwargs).await
    }
}
