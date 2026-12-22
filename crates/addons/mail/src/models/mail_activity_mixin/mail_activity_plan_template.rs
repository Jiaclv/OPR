//! Port of `odoo/addons/mail/models/mail_activity_plan_template.py` (unit
//! mail-mdl-mail_activity_mixin): `MailActivityPlanTemplate`
//! (`mail.activity.plan.template`).

use std::sync::Arc;

use chrono::NaiveDate;
use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DomainSpec, FieldDef, SelectionSpec};
use odoo_orm::fields_temporal::{add, date_context_today, date_from_string, subtract};
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_tools::date_utils::RelativeDelta;

/// `class MailActivityPlanTemplate(models.Model)` (mail_activity_plan_template.py:10).
pub struct MailActivityPlanTemplate;

impl ModelDef for MailActivityPlanTemplate {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("mail.activity.plan.template") // _name
            .description("Activity plan template")     // _description
            .order("sequence, id")                     // _order
            .rec_name("summary")                       // _rec_name
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("plan_id", "mail.activity.plan")
                .string("Plan")
                .ondelete("cascade")
                .required(true)
                .index(true),
            FieldDef::selection("res_model", SelectionSpec::Static(Vec::new()))
                .related("plan_id.res_model"),
            FieldDef::many2one("company_id", "res.company").related("plan_id.company_id"),
            FieldDef::integer("sequence").default(v!(10)),
            FieldDef::many2one("activity_type_id", "mail.activity.type")
                .string("Activity Type")
                .default("_default_activity_type_id")
                .domain(DomainSpec::Expr(
                    "['|', ('res_model', '=', False), '&', ('res_model', '!=', False), ('res_model', '=', parent.res_model)]"
                        .to_string(),
                ))
                .ondelete("restrict")
                .required(true)
                .index(true),
            // Activity type delay fields are ignored in favor of these
            FieldDef::integer("delay_count")
                .string("Interval")
                .default(v!(0))
                .help("Number of days/week/month before executing the action after or before the scheduled plan date."),
            FieldDef::selection(
                "delay_unit",
                SelectionSpec::Static(vec![
                    ("days".into(), "days".into()),
                    ("weeks".into(), "weeks".into()),
                    ("months".into(), "months".into()),
                ]),
            )
            .string("Delay units")
            .help("Unit of delay")
            .required(true)
            .default(v!("days")),
            FieldDef::selection(
                "delay_from",
                SelectionSpec::Static(vec![
                    ("before_plan_date".into(), "Before Plan Date".into()),
                    ("after_plan_date".into(), "After Plan Date".into()),
                ]),
            )
            .string("Trigger")
            .default(v!("before_plan_date"))
            .required(true),
            FieldDef::char("icon")
                .string("Icon")
                .related("activity_type_id.icon")
                .readonly(true),
            FieldDef::char("summary").string("Summary").compute("_compute_summary").store(true).readonly(false),
            FieldDef::selection(
                "responsible_type",
                SelectionSpec::Static(vec![
                    ("on_demand".into(), "Ask at launch".into()),
                    ("other".into(), "Specific User".into()),
                    ("role".into(), "Role".into()),
                ]),
            )
            .default(v!("on_demand"))
            .string("Assignment")
            .required(true)
            .compute("_compute_responsible_type")
            .store(true)
            .readonly(false),
            FieldDef::many2one("responsible_id", "res.users")
                .string("Assigned to")
                .check_company(true)
                .compute("_compute_responsible_id")
                .store(true)
                .readonly(false),
            FieldDef::many2one("role_id", "res.role")
                .string("Role")
                .compute("_compute_role_id")
                .store(true)
                .readonly(false),
            FieldDef::html("note").string("Note").compute("_compute_note").store(true).readonly(false),
            FieldDef::many2one("suggested_next_type_id", "mail.activity.type")
                .string("Suggested Next Activity")
                .related("activity_type_id.suggested_next_type_id"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.constrains('activity_type_id', 'plan_id')
            Method::new("_check_activity_type_res_model", _check_activity_type_res_model)
                .constrains(&["activity_type_id", "plan_id"]),
            // @api.constrains('responsible_id', 'role_id', 'responsible_type')
            Method::new("_check_responsible", _check_responsible)
                .constrains(&["responsible_id", "role_id", "responsible_type"]),
            // @api.depends('activity_type_id')
            Method::new("_compute_note", _compute_note).depends(&["activity_type_id"]),
            // @api.depends('activity_type_id', 'responsible_type')
            Method::new("_compute_responsible_id", _compute_responsible_id)
                .depends(&["activity_type_id", "responsible_type"]),
            // @api.depends('activity_type_id', 'responsible_type')
            Method::new("_compute_role_id", _compute_role_id).depends(&["activity_type_id", "responsible_type"]),
            // @api.depends('activity_type_id')
            Method::new("_compute_responsible_type", _compute_responsible_type).depends(&["activity_type_id"]),
            // @api.depends('activity_type_id')
            Method::new("_compute_summary", _compute_summary).depends(&["activity_type_id"]),
            Method::new("_default_activity_type_id", _default_activity_type_id),
            Method::new("_get_date_deadline", _get_date_deadline),
            Method::new("_determine_responsible", _determine_responsible),
        ]
    }
}

method! {
    /// `_default_activity_type_id(self)` (mail_activity_plan_template.py:24):
    /// the `default=lambda self: self.env.ref('mail.mail_activity_data_todo')`
    /// of `activity_type_id` (a default method returns the id `Value`,
    /// contract §13).
    pub async fn _default_activity_type_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.env.ref('mail.mail_activity_data_todo')`
        let todo_type = recs.env().ref_("mail.mail_activity_data_todo", true).await?;
        Ok(Ret::Value(match todo_type {
            Some(todo_type) => super::id_or_false(&todo_type)?,
            None => Value::Bool(false),
        }))
    }
}

method! {
    /// `_check_activity_type_res_model(self)` (mail_activity_plan_template.py:62),
    /// `@api.constrains('activity_type_id', 'plan_id')`: check that the plan
    /// models are compatible with the template activity type model. Note that
    /// it depends also on "activity_type_id.res_model" and
    /// "plan_id.res_model". That's why this method is called by those models
    /// when the mentioned fields are updated.
    pub async fn _check_activity_type_res_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for template in recs.iter() {
            let activity_type = template.recs("activity_type_id").await?;
            let activity_type_res_model = if activity_type.is_empty() {
                Value::Bool(false)
            } else {
                activity_type.get("res_model").await?
            };
            // Python: `self.filtered(lambda tpl: tpl.activity_type_id.res_model)`
            if !activity_type_res_model.is_truthy() {
                continue;
            }
            let plan_res_model = template.recs("plan_id").await?.get("res_model").await?;
            if activity_type_res_model != plan_res_model {
                // Python: `_('The activity type "%(activity_type_name)s" is not compatible
                //          with the plan "%(plan_name)s" because it is limited to the
                //          model "%(activity_type_model)s".', ...)`
                return Err(OdooError::validation(format!(
                    "The activity type \"{}\" is not compatible with the plan \"{}\" because it is limited to the model \"{}\".",
                    activity_type.get("name").await?.to_string(),
                    template.recs("plan_id").await?.get("name").await?.to_string(),
                    activity_type_res_model.to_string(),
                )));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_responsible(self)` (mail_activity_plan_template.py:80),
    /// `@api.constrains('responsible_id', 'role_id', 'responsible_type')`.
    pub async fn _check_responsible(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for template in recs.iter() {
            let responsible_type = template.get("responsible_type").await?;
            let responsible_id = template.recs("responsible_id").await?;
            let role_id = template.recs("role_id").await?;
            if responsible_type == v!("other") && responsible_id.is_empty() {
                // Python: `self.env._('When selecting "Specific User" assignment,
                //          you must specify a responsible user.')`
                return Err(OdooError::validation(
                    "When selecting \"Specific User\" assignment, you must specify a responsible user.",
                ));
            } else if responsible_type == v!("role") && role_id.is_empty() {
                // Python: `self.env._('When selecting "Role" assignment, you must
                //          specify an assigned role.')`
                return Err(OdooError::validation(
                    "When selecting \"Role\" assignment, you must specify an assigned role.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_note(self)` (mail_activity_plan_template.py:90),
    /// `@api.depends('activity_type_id')`.
    pub async fn _compute_note(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for template in recs.iter() {
            // Python: `template.note = template.activity_type_id.default_note`
            let note = template.recs("activity_type_id").await?.get("default_note").await?;
            template.set("note", note).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_responsible_id(self)` (mail_activity_plan_template.py:95),
    /// `@api.depends('activity_type_id', 'responsible_type')`.
    pub async fn _compute_responsible_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for template in recs.iter() {
            // Python: `template.responsible_id = template.activity_type_id.default_user_id`
            let responsible_id = template.recs("activity_type_id").await?.recs("default_user_id").await?;
            template.set("responsible_id", super::id_or_false(&responsible_id)?).await?;
            // Python: `if template.responsible_type != 'other' and template.responsible_id: False`
            if template.get("responsible_type").await? != v!("other") && !responsible_id.is_empty() {
                template.set("responsible_id", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_role_id(self)` (mail_activity_plan_template.py:102),
    /// `@api.depends('activity_type_id', 'responsible_type')`.
    pub async fn _compute_role_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for template in recs.iter() {
            // Python: `template.role_id = template.activity_type_id.default_role_id`
            let role_id = template.recs("activity_type_id").await?.recs("default_role_id").await?;
            template.set("role_id", super::id_or_false(&role_id)?).await?;
            // Python: `if template.responsible_type != 'role' and template.role_id: False`
            if template.get("responsible_type").await? != v!("role") && !role_id.is_empty() {
                template.set("role_id", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_responsible_type(self)` (mail_activity_plan_template.py:109),
    /// `@api.depends('activity_type_id')`.
    pub async fn _compute_responsible_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for template in recs.iter() {
            let activity_type = template.recs("activity_type_id").await?;
            // Python: `if template.activity_type_id.default_user_id: 'other'
            //          elif template.activity_type_id.default_role_id: 'role'
            //          else: 'on_demand'`
            let responsible_type = if !activity_type.recs("default_user_id").await?.is_empty() {
                v!("other")
            } else if !activity_type.recs("default_role_id").await?.is_empty() {
                v!("role")
            } else {
                v!("on_demand")
            };
            template.set("responsible_type", responsible_type).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_summary(self)` (mail_activity_plan_template.py:119),
    /// `@api.depends('activity_type_id')`.
    pub async fn _compute_summary(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for template in recs.iter() {
            // Python: `template.summary = template.activity_type_id.summary`
            let summary = template.recs("activity_type_id").await?.get("summary").await?;
            template.set("summary", summary).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_date_deadline(self, base_date=False)` (mail_activity_plan_template.py:123):
    /// return the deadline of the activity to be created given the base date.
    pub async fn _get_date_deadline(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_date: Value = p.get("base_date", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `base_date = base_date or fields.Date.context_today(self)`
        let base_date: NaiveDate = if base_date.is_truthy() {
            date_from_string(&base_date)?.ok_or_else(|| {
                OdooError::internal(format!("{} is not a date", base_date.py_repr()))
            })?
        } else {
            date_context_today(recs, None).await?
        };
        let delay_unit = recs.get("delay_unit").await?.to_string();
        let delay_count = recs.get("delay_count").await?.to_i64().unwrap_or_default();
        // Python: `delta = relativedelta(**{self.delay_unit: self.delay_count})`
        let delta = match delay_unit.as_str() {
            "days" => RelativeDelta::days(delay_count),
            "weeks" => RelativeDelta::weeks(delay_count),
            "months" => RelativeDelta::months(delay_count),
            other => return Err(OdooError::internal(format!("Invalid delay unit {other:?}"))),
        };
        // Python: `if self.delay_from == 'after_plan_date': return base_date + delta
        //          return base_date - delta`
        if recs.get("delay_from").await? == v!("after_plan_date") {
            Ok(Ret::Value(Value::from(add(base_date, delta)?)))
        } else {
            Ok(Ret::Value(Value::from(subtract(base_date, delta)?)))
        }
    }
}

method! {
    /// `_determine_responsible(self, on_demand_responsible, on_demand_responsible_fname,
    /// applied_on_record, on_demand_role=False)` (mail_activity_plan_template.py:132):
    /// determine the responsible for the activity based on the template
    /// for the given record and on demand responsible.
    ///
    /// Based on the responsible_type, this method will determine the responsible
    /// to set on the activity for the given record (applied_on_record).
    /// Following the responsible_type:
    /// - on_demand: on_demand_responsible is used as responsible (allow to set it
    ///   when using the template)
    /// - other: the responsible field is used (preset user at the template level)
    ///
    /// Other module can extend it and base the responsible on the record on which
    /// the activity will be set. Ex.: 'coach' on employee record will assign the
    /// coach user of the employee.
    ///
    /// :param <res.user> on_demand_responsible: on demand responsible (its ids
    ///   through the dynamic call, contract §13)
    /// :param str on_demand_responsible_fname: name of the user field of the applied
    ///   record to find the responsible when not given by 'on_demand_responsible'
    /// :param recordset applied_on_record: the record on which the activity
    ///   will be created (its ids through the dynamic call)
    /// :param <res.role> on_demand_role: role chosen at launch, used only to know
    ///   whether a user is still required for on-demand templates
    /// :returns: {'responsible': <res.users ids>, 'error': str|False, 'warning': str|False}
    ///   (the responsible travels as ids: a recordset cannot be stored in a
    ///   `Value`, contract §14)
    pub async fn _determine_responsible(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let on_demand_responsible: Value = p.get("on_demand_responsible", Value::Bool(false))?;
        let on_demand_responsible_fname: String = p.get("on_demand_responsible_fname", String::new())?;
        let applied_on_record: Value = p.get("applied_on_record", Value::Bool(false))?;
        let on_demand_role: Value = p.get("on_demand_role", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        let mut error = Value::Bool(false);
        let mut error_detail = String::new();
        let warning = Value::Bool(false);
        let responsible: Value;
        let responsible_type = recs.get("responsible_type").await?;
        if responsible_type == v!("other") {
            // Python: `responsible = self.responsible_id`
            responsible = super::id_or_false(&recs.recs("responsible_id").await?)?;
        } else if responsible_type == v!("role") {
            // Python: `responsible = self.env['res.users']` — the empty recordset
            responsible = Value::Bool(false);
        } else if responsible_type == v!("on_demand") {
            let mut current = on_demand_responsible.clone();
            if !current.is_truthy() && !on_demand_role.is_truthy() && !on_demand_responsible_fname.is_empty() {
                // Python: `try: user = applied_on_record.mapped(on_demand_responsible_fname)
                //         except Exception: error_detail = _("We were not able to fetch value
                //         of field '%(field)s'", field=...)`
                // The applied recordset travels as ids (contract §13); the port
                // browses them on the plan's target model (`plan_id.res_model`),
                // the only model plans are applied on — a caller passing another
                // model takes the warning path (see the status file).
                let applied_model = recs.recs("plan_id").await?.get("res_model").await?;
                let mapped = match applied_model.as_str() {
                    Some(model) if recs.env().contains_model(model) => {
                        recs.env()
                            .model(model)
                            .browse(super::ids_of_value(&applied_on_record))
                            .mapped_recs(&on_demand_responsible_fname)
                            .await
                    }
                    _ => Err(OdooError::internal("the applied recordset model is unknown")),
                };
                match mapped {
                    Err(_) => {
                        error_detail = format!(
                            "We were not able to fetch value of field '{}'",
                            on_demand_responsible_fname
                        );
                    }
                    Ok(user) => {
                        // Python: `if not isinstance(user, self.pool['res.users']):
                        //          error_detail = _('The field "%(field_name)s" must be
                        //          related to the res.users model.', field_name=...)`
                        if user.model_name() != "res.users" {
                            error_detail = format!(
                                "The field \"{}\" must be related to the res.users model.",
                                on_demand_responsible_fname,
                            );
                        } else if !user.is_empty() {
                            // Python: `responsible = user[0]`
                            current = Value::Int(super::db_id(&user.ids()[0])?);
                        }
                    }
                }
            }
            if !current.is_truthy() && !on_demand_role.is_truthy() {
                // Python: `error = _('No responsible or role specified for
                //          %(activity_type_name)s: %(activity_summary)s.%(error_detail)s', ...)`
                let error_detail_suffix = if error_detail.is_empty() {
                    String::new()
                } else {
                    format!("\n\n{error_detail}")
                };
                error = Value::from(format!(
                    "No responsible or role specified for {}: {}.{}",
                    recs.recs("activity_type_id").await?.get("name").await?.to_string(),
                    {
                        let summary = recs.get("summary").await?;
                        if summary.is_truthy() {
                            summary.to_string()
                        } else {
                            "-".to_string()
                        }
                    },
                    error_detail_suffix,
                ));
            }
            responsible = current;
        } else {
            // Python: `raise ValueError(f'Invalid responsible value {self.responsible_type}.')`
            return Err(OdooError::internal(format!("Invalid responsible value {}.", responsible_type.to_string())));
        }
        // Python: `return {'responsible': responsible, 'error': error, 'warning': warning}`
        Ok(Ret::Value(Value::Object(vals! {
            "responsible": responsible,
            "error": error,
            "warning": warning,
        })))
    }
}

/// The classes of this Python file, in the file order.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(MailActivityPlanTemplate)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_and_fields_match_the_python_definitions() {
        let template = MailActivityPlanTemplate;
        assert_eq!(template.module(), "mail");
        let meta = template.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.activity.plan.template"));
        assert_eq!(meta.description.as_deref(), Some("Activity plan template"));
        assert_eq!(meta.order.as_deref(), Some("sequence, id"));
        assert_eq!(meta.rec_name.as_deref(), Some("summary"));

        let fields = template.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "plan_id", "res_model", "company_id", "sequence", "activity_type_id", "delay_count",
                "delay_unit", "delay_from", "icon", "summary", "responsible_type", "responsible_id",
                "role_id", "note", "suggested_next_type_id",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // plan_id: required, indexed, cascade
        let plan_id = field("plan_id");
        assert_eq!(plan_id.required, Some(true));
        assert_eq!(plan_id.index, Some(odoo_orm::fields::IndexSpec::BTree));
        assert_eq!(
            match &plan_id.args {
                odoo_orm::fields::FieldArgs::Many2one { ondelete, .. } => ondelete.clone(),
                _ => None,
            },
            Some("cascade".to_string()),
        );
        // activity_type_id: the parent-referencing domain, restrict ondelete
        let activity_type_id = field("activity_type_id");
        assert_eq!(activity_type_id.required, Some(true));
        let odoo_orm::fields::FieldArgs::Many2one { domain, ondelete, .. } = &activity_type_id.args else {
            panic!("activity_type_id is a many2one");
        };
        let odoo_orm::fields::DomainSpec::Expr(expr) = domain else {
            panic!("the domain is the client-side expression of the Python source");
        };
        assert!(
            expr.contains("('res_model', '=', parent.res_model)"),
            "{expr}"
        );
        assert_eq!(ondelete.clone(), Some("restrict".to_string()));
        // responsible_type: stored compute with a default
        let responsible_type = field("responsible_type");
        assert_eq!(responsible_type.store, Some(true));
        assert_eq!(responsible_type.readonly, Some(false));
        assert_eq!(responsible_type.required, Some(true));
        assert_eq!(responsible_type.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_responsible_type"));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailActivityPlanTemplate.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_check_activity_type_res_model",
                "_check_responsible",
                "_compute_note",
                "_compute_responsible_id",
                "_compute_role_id",
                "_compute_responsible_type",
                "_compute_summary",
                "_default_activity_type_id",
                "_get_date_deadline",
                "_determine_responsible",
            ]
        );
        let flags_of = |name: &str| {
            methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        // @api.constrains('responsible_id', 'role_id', 'responsible_type')
        assert_eq!(
            flags_of("_check_responsible").constrains,
            vec!["responsible_id", "role_id", "responsible_type"]
        );
        // @api.depends('activity_type_id', 'responsible_type')
        assert_eq!(
            flags_of("_compute_role_id").depends,
            vec!["activity_type_id", "responsible_type"]
        );
    }

    #[test]
    fn test_defs_lists_the_template() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(names, vec![Some("mail.activity.plan.template".to_string())]);
    }
}
