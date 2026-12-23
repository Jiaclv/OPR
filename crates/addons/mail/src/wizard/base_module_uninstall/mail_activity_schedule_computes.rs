//! Port of `odoo/addons/mail/wizard/mail_activity_schedule.py` (unit
//! mail-wiz-base_module_uninstall), part 2: the compute, onchange and
//! constraint methods of `MailActivitySchedule` (`mail.activity.schedule`).
//! The model description, `default_get` and the scheduling API live in the
//! sibling module `mail_activity_schedule`.

use std::collections::BTreeSet;

use odoo::prelude::*;
use odoo_orm::fields_temporal;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::Params;
use odoo_orm::prelude::*;

use super::mail_activity_schedule::{
    applied_on_of_value, parse_res_ids, res_ids_repr, _BATCH_SIZE,
};

method! {
    /// `_compute_res_model_id(self)` (mail_activity_schedule.py:104),
    /// `@api.depends('res_model')`.
    pub async fn _compute_res_model_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // self.filtered(lambda a: not a.res_model).res_model_id = False
        let without_model = recs
            .filtered(|a| {
                Box::pin(async move { Ok(!a.get("res_model").await?.is_truthy()) })
            })
            .await?;
        without_model.set("res_model_id", false).await?;
        // for scheduler in self.filtered('res_model'):
        //     scheduler.res_model_id = self.env['ir.model']._get_id(scheduler.res_model)
        for scheduler in recs.filtered_field("res_model").await?.iter() {
            let res_model = scheduler.get("res_model").await?;
            let model_id = super::ret_value(
                recs.model("ir.model").call("_get_id", &[res_model], &Object::new()).await?,
                "ir.model._get_id",
            )?;
            scheduler.set("res_model_id", model_id).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_res_ids(self)` (mail_activity_schedule.py:110),
    /// `@api.depends_context('active_ids')`.
    pub async fn _compute_res_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let context = recs.env().context();
        // for scheduler in self.filtered(lambda scheduler: not scheduler.res_ids):
        for scheduler in recs
            .filtered(|scheduler| {
                Box::pin(async move { Ok(!scheduler.get("res_ids").await?.is_truthy()) })
            })
            .await?
            .iter()
        {
            // active_res_ids = parse_res_ids(context.get('active_ids'), self.env)
            let active_ids = context.get("active_ids").cloned().unwrap_or(Value::Null);
            let active_res_ids = parse_res_ids(&active_ids, recs.env())?;
            if !active_res_ids.is_empty() && (active_res_ids.len() as i64) <= _BATCH_SIZE {
                // scheduler.res_ids = f"{context['active_ids']}"
                scheduler
                    .set(
                        "res_ids",
                        res_ids_repr(active_ids.as_slice().unwrap_or_default().to_vec()),
                    )
                    .await?;
            } else if active_res_ids.is_empty() {
                // elif not active_res_ids and context.get('active_id'):
                //     scheduler.res_ids = f"{[context['active_id']]}"
                let active_id = context.get("active_id").cloned().unwrap_or(Value::Null);
                if active_id.is_truthy() {
                    scheduler.set("res_ids", res_ids_repr(vec![active_id])).await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_company_id(self)` (mail_activity_schedule.py:120),
    /// `@api.depends('res_model_id', 'res_ids')`.
    pub async fn _compute_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // self.filtered(lambda a: not a.res_model).company_id = False
        let without_model = recs
            .filtered(|a| {
                Box::pin(async move { Ok(!a.get("res_model").await?.is_truthy()) })
            })
            .await?;
        without_model.set("company_id", false).await?;
        // for scheduler in self.filtered('res_model'):
        for scheduler in recs.filtered_field("res_model").await?.iter() {
            // applied_on = scheduler._get_applied_on_records()
            let applied_on_value = super::ret_value(
                scheduler.call("_get_applied_on_records", &[], &Object::new()).await?,
                "_get_applied_on_records",
            )?;
            let applied_on = applied_on_of_value(&scheduler, &applied_on_value)?;
            // scheduler.company_id = (applied_on and 'company_id' in applied_on[0]._fields
            //                         and applied_on[0].company_id) or self.env.company
            let mut company: Option<Records> = None;
            if let Some(applied_on) = applied_on {
                if !applied_on.is_empty() && applied_on.contains_field("company_id") {
                    let first_company = applied_on.at(0)?.recs("company_id").await?;
                    if !first_company.is_empty() {
                        company = Some(first_company);
                    }
                }
            }
            let company = match company {
                Some(company) => company,
                None => recs.env().company().await?,
            };
            scheduler.set("company_id", super::id_or_false(&company)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_error(self)` (mail_activity_schedule.py:130), `@api.depends(...)`
    /// of the whole set of writable fields that can change the computed error:
    /// fill `error` / `has_error` / `warning` / `has_warning`.
    pub async fn _compute_error(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for scheduler in recs.iter() {
            // errors = set(); warnings = set() — the port keeps them sorted
            // (Python set order is arbitrary; see the status file)
            let mut errors: BTreeSet<String> = BTreeSet::new();
            let mut warnings: BTreeSet<String> = BTreeSet::new();
            // applied_on — Python binds it inside `if scheduler.res_model:`; a
            // plan without a res_model reads the unbound name there (a
            // NameError), the port passes the falsy value (the template checks
            // raise the same failure when iterating `None`)
            let mut applied_on_value = Value::Bool(false);
            // if scheduler.res_model:
            if scheduler.get("res_model").await?.is_truthy() {
                applied_on_value = super::ret_value(
                    scheduler.call("_get_applied_on_records", &[], &Object::new()).await?,
                    "_get_applied_on_records",
                )?;
                let applied_on = applied_on_of_value(&scheduler, &applied_on_value)?;
                // if applied_on and ('company_id' in scheduler.env[applied_on._name]._fields and
                //                 len(applied_on.mapped('company_id')) > 1)
                if let Some(applied_on) = applied_on.as_ref() {
                    if !applied_on.is_empty()
                        && scheduler.model(applied_on.model_name()).contains_field("company_id")
                        && applied_on.mapped_recs("company_id").await?.len() > 1
                    {
                        errors.insert("The records must belong to the same company.".to_string());
                    }
                }
            }
            // if scheduler.plan_id:
            let plan = scheduler.recs("plan_id").await?;
            if !plan.is_empty() {
                // errors |= set(scheduler._check_plan_templates_error(applied_on))
                let errors_value = super::ret_value(
                    scheduler
                        .call("_check_plan_templates_error", &[applied_on_value.clone()], &Object::new())
                        .await?,
                    "_check_plan_templates_error",
                )?;
                for error in errors_value.as_slice().unwrap_or_default() {
                    errors.insert(error.to_string());
                }
                // warnings |= set(scheduler._check_plan_templates_warning(applied_on))
                let warnings_value = super::ret_value(
                    scheduler
                        .call("_check_plan_templates_warning", &[applied_on_value.clone()], &Object::new())
                        .await?,
                    "_check_plan_templates_warning",
                )?;
                for warning in warnings_value.as_slice().unwrap_or_default() {
                    warnings.insert(warning.to_string());
                }
                // if not scheduler.res_ids:
                if !scheduler.get("res_ids").await?.is_truthy() {
                    errors.insert("Can't launch a plan without a record.".to_string());
                }
            }
            // if not scheduler.res_ids and not scheduler.activity_user_id:
            if !scheduler.get("res_ids").await?.is_truthy()
                && scheduler.recs("activity_user_id").await?.is_empty()
            {
                errors.insert("Can't schedule activities without either a record or a user.".to_string());
            }
            // if errors:
            if !errors.is_empty() {
                let error_header = if !plan.is_empty() {
                    format!("The plan \"{}\" cannot be launched:", plan.get("name").await?)
                } else {
                    "The activity cannot be launched:".to_string()
                };
                let error_body = format!(
                    "<ul>{}</ul>",
                    errors.iter().map(|error| format!("<li>{error}</li>")).collect::<Vec<_>>().join("")
                );
                scheduler.set("error", format!("{error_header}{error_body}")).await?;
                scheduler.set("has_error", true).await?;
                scheduler.set("has_warning", false).await?;
            } else {
                scheduler.set("error", false).await?;
                scheduler.set("has_error", false).await?;
            }

            // if warnings:
            if !warnings.is_empty() {
                let warning_header = if !plan.is_empty() {
                    "Some activities are unassigned and will be assigned to you:".to_string()
                } else {
                    "The activity can be launched, with these additional effects:".to_string()
                };
                let warning_body = format!(
                    "<ul>{}</ul>",
                    warnings.iter().map(|warning| format!("<li>{warning}</li>")).collect::<Vec<_>>().join("")
                );
                scheduler.set("warning", format!("{warning_header}{warning_body}")).await?;
                scheduler.set("has_warning", true).await?;
            } else {
                scheduler.set("warning", false).await?;
                scheduler.set("has_warning", false).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_is_batch_mode(self)` (mail_activity_schedule.py:176),
    /// `@api.depends('res_ids')`.
    pub async fn _compute_is_batch_mode(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for scheduler in recs.iter() {
            // scheduler.is_batch_mode = len(scheduler._evaluate_res_ids()) > 1
            let res_ids = super::ret_value(
                scheduler.call("_evaluate_res_ids", &[], &Object::new()).await?,
                "_evaluate_res_ids",
            )?;
            scheduler
                .set("is_batch_mode", res_ids.as_slice().unwrap_or_default().len() > 1)
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_plan_available_ids(self)` (mail_activity_schedule.py:181),
    /// `@api.depends('company_id', 'res_model')`.
    pub async fn _compute_plan_available_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for scheduler in recs.iter() {
            // scheduler.plan_available_ids = self.env['mail.activity.plan'].search(
            //     scheduler._get_plan_available_base_domain())
            let domain = super::ret_value(
                scheduler.call("_get_plan_available_base_domain", &[], &Object::new()).await?,
                "_get_plan_available_base_domain",
            )?;
            let plans = scheduler.model("mail.activity.plan").search(&domain, 0, None, None).await?;
            scheduler.set("plan_available_ids", super::rec_ids_value(&plans)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_plan_id(self)` (mail_activity_schedule.py:187),
    /// `@api.depends_context('plan_mode')` + `@api.depends('plan_available_ids')`.
    pub async fn _compute_plan_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for scheduler in recs.iter() {
            // if self.env.context.get('plan_mode'):
            if recs.env().context().get("plan_mode").is_some_and(Value::is_truthy) {
                // scheduler.plan_id = scheduler.env['mail.activity.plan'].search(
                //     [('id', 'in', scheduler.plan_available_ids.ids)], order='id', limit=1)
                let available = scheduler.recs("plan_available_ids").await?;
                let ids = Value::from_vec(
                    available.ids().iter().filter_map(Id::as_i64).map(Value::Int).collect::<Vec<_>>(),
                );
                let plan = scheduler
                    .model("mail.activity.plan")
                    .search(&v!([v!(["id", "in", ids])]), 0, Some(1), Some("id"))
                    .await?;
                scheduler.set("plan_id", super::id_or_false(&plan)?).await?;
            } else {
                scheduler.set("plan_id", false).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_plan_id(self)` (mail_activity_schedule.py:196),
    /// `@api.onchange('plan_id')`: reset UX.
    pub async fn _onchange_plan_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if !recs.recs("plan_id").await?.is_empty() {
            recs.set("activity_type_id", false).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_plan_date(self)` (mail_activity_schedule.py:202),
    /// `@api.depends('res_model', 'res_ids')`.
    pub async fn _compute_plan_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // self.plan_date = fields.Date.context_today(self)
        let today = fields_temporal::date_context_today(recs, None).await?;
        recs.set("plan_date", Value::from(today)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_plan_schedule_line_ids(self)` (mail_activity_schedule.py:206),
    /// `@api.depends('plan_date', 'plan_id', 'plan_on_demand_user_id',
    /// 'plan_on_demand_role_id', 'res_model', 'res_ids')`: build the schedule
    /// preview lines of the plan templates.
    pub async fn _compute_plan_schedule_line_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // self.plan_schedule_line_ids = False
        recs.set("plan_schedule_line_ids", false).await?;
        for scheduler in recs.iter() {
            let mut schedule_line_values_list: Vec<Object> = Vec::new();
            // for template in scheduler.plan_id.template_ids:
            for template in scheduler.recs("plan_id").await?.recs("template_ids").await?.iter() {
                // schedule_line_values = {'line_description':
                //     template.summary or template.activity_type_id.name}
                let summary = template.get("summary").await?;
                let line_description = if summary.is_truthy() {
                    summary
                } else {
                    template.recs("activity_type_id").await?.get("name").await?
                };
                let mut schedule_line_values = vals! {"line_description": line_description};

                // try to determine responsible user, light re-coding of
                // '_determine_responsible' but we don't always have a target record here
                // responsible_user = False
                let mut responsible_user = Value::Bool(false);
                // res_ids = scheduler._evaluate_res_ids()
                let res_ids = super::ret_value(
                    scheduler.call("_evaluate_res_ids", &[], &Object::new()).await?,
                    "_evaluate_res_ids",
                )?;
                if template.recs("responsible_id").await?.is_empty() {
                    // elif template.responsible_type == 'on_demand':
                    //     responsible_user = scheduler.plan_on_demand_user_id
                    if template.get("responsible_type").await? == v!("on_demand") {
                        responsible_user = super::id_or_false(&scheduler.recs("plan_on_demand_user_id").await?)?;
                    // elif scheduler.res_model and res_ids and len(res_ids) == 1:
                    } else if scheduler.get("res_model").await?.is_truthy()
                        && res_ids.is_truthy()
                        && res_ids.as_slice().unwrap_or_default().len() == 1
                    {
                        let res_model = scheduler.get("res_model").await?;
                        let Some(model) = res_model.as_str() else {
                            return Err(OdooError::internal(
                                "_compute_plan_schedule_line_ids: res_model is not a string",
                            ));
                        };
                        let record = scheduler.model(model).browse(super::ids_of_value(&res_ids));
                        // if record.exists():
                        if !record.exists().await?.is_empty() {
                            // responsible_user = template._determine_responsible(
                            //     scheduler.plan_on_demand_user_id,
                            //     scheduler.activity_user_id_fname,
                            //     record,
                            // )['responsible']
                            responsible_user = super::ret_value(
                                template
                                    .call(
                                        "_determine_responsible",
                                        &[
                                            super::rec_ids_value(&scheduler.recs("plan_on_demand_user_id").await?)?,
                                            scheduler.get("activity_user_id_fname").await?,
                                            super::rec_ids_value(&record)?,
                                        ],
                                        &Object::new(),
                                    )
                                    .await?,
                                "_determine_responsible",
                            )?
                            .get("responsible")
                            .cloned()
                            .unwrap_or(Value::Bool(false));
                        }
                    }
                } else {
                    // if template.responsible_id: responsible_user = template.responsible_id
                    responsible_user = super::id_or_false(&template.recs("responsible_id").await?)?;
                }
                // if responsible_user:
                if responsible_user.is_truthy() {
                    schedule_line_values.insert("responsible_user_id".to_string(), responsible_user);
                }
                // if template.responsible_type == 'role': role = template.role_id
                // elif template.responsible_type == 'on_demand': role = scheduler.plan_on_demand_role_id
                // else: role = self.env['res.role']
                let responsible_type = template.get("responsible_type").await?;
                let role = if responsible_type == v!("role") {
                    template.recs("role_id").await?
                } else if responsible_type == v!("on_demand") {
                    scheduler.recs("plan_on_demand_role_id").await?
                } else {
                    scheduler.model("res.role")
                };
                // if role: schedule_line_values['role_id'] = role.id
                if !role.is_empty() {
                    schedule_line_values.insert("role_id".to_string(), super::id_or_false(&role)?);
                }
                // activity_date_deadline = False; if scheduler.plan_date:
                //     activity_date_deadline = template._get_date_deadline(scheduler.plan_date)
                //     schedule_line_values['line_date_deadline'] = activity_date_deadline
                if scheduler.get("plan_date").await?.is_truthy() {
                    let activity_date_deadline = super::ret_value(
                        template
                            .call("_get_date_deadline", &[scheduler.get("plan_date").await?], &Object::new())
                            .await?,
                        "_get_date_deadline",
                    )?;
                    schedule_line_values.insert("line_date_deadline".to_string(), activity_date_deadline);
                }

                // append main line before handling next activities
                schedule_line_values_list.push(schedule_line_values);

                // scheduler.plan_schedule_line_ids = [(5,)] + [(0, 0, values)
                //     for values in schedule_line_values_list]
                let mut commands = vec![Value::Tuple(vec![v!(5)])];
                for values in &schedule_line_values_list {
                    commands.push(Value::Tuple(vec![v!(0), v!(0), Value::Object(values.clone())]));
                }
                scheduler.set("plan_schedule_line_ids", Value::from_vec(commands)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_activity_type_available_ids(self)` (mail_activity_schedule.py:253),
    /// `@api.depends("res_model")`.
    pub async fn _compute_activity_type_available_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for scheduler in recs.iter() {
            // scheduler.activity_type_available_ids = self.env["mail.activity.type"].search(
            //     scheduler._get_activity_type_available_base_domain())
            let domain = super::ret_value(
                scheduler
                    .call("_get_activity_type_available_base_domain", &[], &Object::new())
                    .await?,
                "_get_activity_type_available_base_domain",
            )?;
            let types = scheduler.model("mail.activity.type").search(&domain, 0, None, None).await?;
            scheduler.set("activity_type_available_ids", super::rec_ids_value(&types)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_activity_type_id(self)` (mail_activity_schedule.py:260),
    /// `@api.depends('res_model')`.
    pub async fn _compute_activity_type_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for scheduler in recs.iter() {
            let activity_type = scheduler.recs("activity_type_id").await?;
            let res_model = scheduler.get("res_model").await?;
            // if not scheduler.activity_type_id or (scheduler.activity_type_id.res_model
            //     and scheduler.res_model
            //     and scheduler.activity_type_id.res_model != scheduler.res_model):
            let mut needs_default = activity_type.is_empty();
            if !needs_default {
                let type_res_model = activity_type.get("res_model").await?;
                if type_res_model.is_truthy() && res_model.is_truthy() && type_res_model != res_model {
                    needs_default = true;
                }
            }
            if needs_default {
                // scheduler.activity_type_id = scheduler.env['mail.activity']
                //     ._default_activity_type_for_model(scheduler.res_model)
                let default_type = super::ret_records_of(
                    scheduler
                        .model("mail.activity")
                        .call("_default_activity_type_for_model", &[res_model], &Object::new())
                        .await?,
                    &scheduler.model("mail.activity.type"),
                );
                scheduler.set("activity_type_id", super::id_or_false(&default_type)?).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_activity_type_id(self)` (mail_activity_schedule.py:268),
    /// `@api.onchange('activity_type_id')`: reset UX.
    pub async fn _onchange_activity_type_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if !recs.recs("activity_type_id").await?.is_empty() {
            recs.set("plan_id", false).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_date_deadline(self)` (mail_activity_schedule.py:274),
    /// `@api.depends('activity_type_id')`.
    pub async fn _compute_date_deadline(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for scheduler in recs.iter() {
            let activity_type = scheduler.recs("activity_type_id").await?;
            // if scheduler.activity_type_id.delay_count:
            if activity_type.get("delay_count").await?.is_truthy() {
                // scheduler.date_deadline = scheduler.activity_type_id._get_date_deadline()
                let deadline = super::ret_value(
                    activity_type.call("_get_date_deadline", &[], &Object::new()).await?,
                    "_get_date_deadline",
                )?;
                scheduler.set("date_deadline", deadline).await?;
            // elif not scheduler.date_deadline:
            } else if !scheduler.get("date_deadline").await?.is_truthy() {
                // scheduler.date_deadline = fields.Date.context_today(scheduler)
                let today = fields_temporal::date_context_today(&scheduler, None).await?;
                scheduler.set("date_deadline", Value::from(today)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_summary(self)` (mail_activity_schedule.py:282),
    /// `@api.depends('activity_type_id')`.
    pub async fn _compute_summary(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for scheduler in recs.iter() {
            let activity_type = scheduler.recs("activity_type_id").await?;
            // if scheduler.activity_type_id.summary:
            let type_summary = activity_type.get("summary").await?;
            if type_summary.is_truthy() {
                scheduler.set("summary", type_summary).await?;
            // elif not scheduler.summary:
            //     scheduler.summary = scheduler.activity_type_id.name
            } else if !scheduler.get("summary").await?.is_truthy() {
                scheduler.set("summary", activity_type.get("name").await?).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_phone(self)` (mail_activity_schedule.py:290),
    /// `@api.depends('activity_type_id', 'res_model', 'res_ids')`.
    pub async fn _compute_phone(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for scheduler in recs.iter() {
            // records = scheduler._get_applied_on_records()
            let applied_on_value = super::ret_value(
                scheduler.call("_get_applied_on_records", &[], &Object::new()).await?,
                "_get_applied_on_records",
            )?;
            let applied_on = applied_on_of_value(&scheduler, &applied_on_value)?;
            let applied_on_len = applied_on.as_ref().map(|records| records.len()).unwrap_or(0);
            // if scheduler.activity_category != 'phonecall' or not records or len(records) != 1:
            if scheduler.get("activity_category").await? != v!("phonecall") || applied_on_len != 1 {
                scheduler.set("phone", false).await?;
                continue;
            }
            // scheduler.phone = scheduler._get_phone_number(records)
            let records = applied_on.unwrap_or_else(|| scheduler.browse(()));
            let phone = super::ret_value(
                scheduler
                    .call("_get_phone_number", &[super::rec_ids_value(&records)?], &Object::new())
                    .await?,
                "_get_phone_number",
            )?;
            scheduler.set("phone", phone).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_note(self)` (mail_activity_schedule.py:299),
    /// `@api.depends('activity_type_id')`.
    pub async fn _compute_note(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // for scheduler in self.filtered(lambda s: s.activity_type_id.default_note):
        let with_default_note = recs
            .filtered(|scheduler| {
                Box::pin(async move {
                    Ok(scheduler
                        .recs("activity_type_id")
                        .await?
                        .get("default_note")
                        .await?
                        .is_truthy())
                })
            })
            .await?;
        for scheduler in with_default_note.iter() {
            scheduler
                .set("note", scheduler.recs("activity_type_id").await?.get("default_note").await?)
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_activity_user_id(self)` (mail_activity_schedule.py:304),
    /// `@api.depends('activity_type_id')`.
    pub async fn _compute_activity_user_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for scheduler in recs.iter() {
            let activity_type = scheduler.recs("activity_type_id").await?;
            // if scheduler.activity_type_id.default_user_id or scheduler.activity_type_id.default_role_id:
            if activity_type.get("default_user_id").await?.is_truthy()
                || activity_type.get("default_role_id").await?.is_truthy()
            {
                // scheduler.activity_user_id = scheduler.activity_type_id.default_user_id
                scheduler
                    .set("activity_user_id", super::id_or_false(&activity_type.recs("default_user_id").await?)?)
                    .await?;
            // elif not scheduler.activity_user_id and not scheduler.activity_role_id:
            } else if scheduler.recs("activity_user_id").await?.is_empty()
                && scheduler.recs("activity_role_id").await?.is_empty()
            {
                // scheduler.activity_user_id = self.env.user
                scheduler
                    .set("activity_user_id", super::id_or_false(&recs.env().user())?)
                    .await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_activity_role_id(self)` (mail_activity_schedule.py:312),
    /// `@api.depends('activity_type_id')`.
    pub async fn _compute_activity_role_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for scheduler in recs.iter() {
            let activity_type = scheduler.recs("activity_type_id").await?;
            // if scheduler.activity_type_id.default_user_id or scheduler.activity_type_id.default_role_id:
            if activity_type.get("default_user_id").await?.is_truthy()
                || activity_type.get("default_role_id").await?.is_truthy()
            {
                // scheduler.activity_role_id = scheduler.activity_type_id.default_role_id
                scheduler
                    .set("activity_role_id", super::id_or_false(&activity_type.recs("default_role_id").await?)?)
                    .await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_consistency(self)` (mail_activity_schedule.py:321),
    /// `@api.constrains('res_model_id', 'res_ids', 'plan_id',
    /// 'plan_on_demand_user_id', 'activity_type_id', 'activity_user_id')`:
    /// any writable fields that can change the computed error field.
    pub async fn _check_consistency(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // for scheduler in self.filtered('error'):
        //     raise ValidationError(html2plaintext(scheduler.error))
        for scheduler in recs.filtered_field("error").await?.iter() {
            let error = scheduler.get("error").await?;
            let Some(error) = error.as_str() else {
                return Err(OdooError::internal("_check_consistency: error is not a string"));
            };
            return Err(OdooError::validation(odoo_tools::mail::html2plaintext(
                Some(error),
                None,
                true,
            )));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_res_ids(self)` (mail_activity_schedule.py:326),
    /// `@api.constrains('res_ids')`: check res_ids is a valid list of integers
    /// (or Falsy).
    pub async fn _check_res_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for scheduler in recs.iter() {
            // scheduler._evaluate_res_ids() — raises on an invalid value
            scheduler.call("_evaluate_res_ids", &[], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}
