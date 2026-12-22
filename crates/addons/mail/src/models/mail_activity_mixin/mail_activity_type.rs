//! Port of `odoo/addons/mail/models/mail_activity_type.py` (unit
//! mail-mdl-mail_activity_mixin): `MailActivityType` (`mail.activity.type`).

use std::sync::Arc;

use chrono::NaiveDate;
use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DomainSpec, FieldDef, SelectionSpec};
use odoo_orm::fields_selection::selection_description_selection;
use odoo_orm::fields_temporal::{add, date_context_today, date_from_string};
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_tools::date_utils::RelativeDelta;

use super::{db_id, ids_value_list, or_false, rec_ids_value, ret_value};

/// `class MailActivityType(models.Model)` (mail_activity_type.py:10):
/// Activity Types are used to categorize activities. Each type is a different
/// kind of activity e.g. call, mail, meeting. An activity can be generic i.e.
/// available for all models using activities; or specific to a model in which
/// case res_model field should be used.
pub struct MailActivityType;

impl ModelDef for MailActivityType {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("mail.activity.type") // _name
            .description("Activity Type")     // _description
            .order("sequence, id")            // _order
            .rec_name("name")                 // _rec_name
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Name").required(true).translate(true),
            FieldDef::char("summary").string("Default Summary").translate(true),
            FieldDef::integer("sequence").string("Sequence").default(v!(10)),
            FieldDef::boolean("active").default(v!(true)),
            FieldDef::many2one("create_uid", "res.users").index(true),
            FieldDef::integer("delay_count")
                .string("Schedule")
                .default(v!(0))
                .help("Number of days/week/month before executing the action. It allows to plan the action deadline."),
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
            FieldDef::char("delay_label").compute("_compute_delay_label"),
            FieldDef::selection(
                "delay_from",
                SelectionSpec::Static(vec![
                    ("current_date".into(), "after previous activity completion date".into()),
                    ("previous_activity".into(), "after previous activity deadline".into()),
                ]),
            )
            .string("Delay Type")
            .help("Type of delay")
            .required(true)
            .default(v!("previous_activity")),
            FieldDef::char("icon").string("Icon").help("Material Symbols icon e.g. checklist"),
            FieldDef::selection(
                "decoration_type",
                SelectionSpec::Static(vec![
                    ("warning".into(), "Alert".into()),
                    ("danger".into(), "Error".into()),
                ]),
            )
            .string("Decoration Type")
            .help("Change the background color of the related activities of this type."),
            FieldDef::selection("res_model", SelectionSpec::Method("_get_model_selection"))
                .string("Model")
                .help(
                    "Specify a model if the activity should be specific to a model \
                     and not available when managing activities for other models.",
                ),
            FieldDef::many2one("suggested_next_type_id", "mail.activity.type")
                .string("Suggest Next Activity")
                .domain(DomainSpec::Expr("['|', ('res_model', '=', False), ('res_model', '=', res_model)]".to_string()))
                .help("Suggest this activity once the current one is marked as done."),
            FieldDef::many2many(
                "previous_type_ids",
                "mail.activity.type",
                "mail_activity_rel",
                "recommended_id",
                "activity_id",
            )
            .domain(DomainSpec::Expr("['|', ('res_model', '=', False), ('res_model', '=', res_model)]".to_string()))
            .string("Preceding Activities"),
            FieldDef::selection(
                "category",
                SelectionSpec::Static(vec![
                    ("default".into(), "None".into()),
                    ("upload_file".into(), "Upload Document".into()),
                    ("phonecall".into(), "Phonecall".into()),
                ]),
            )
            .default(v!("default"))
            .string("Action")
            .help(
                "Actions may trigger specific behavior like opening calendar view or \
                 automatically mark as done when a document is uploaded",
            ),
            FieldDef::many2many("mail_template_ids", "mail.template", "", "", "").string("Email templates"),
            FieldDef::many2one("default_user_id", "res.users").string("Default User"),
            FieldDef::many2one("default_role_id", "res.role").string("Role"),
            FieldDef::html("default_note").string("Default Note").translate(true),
            FieldDef::selection(
                "kpi_provider_visibility",
                SelectionSpec::Static(vec![
                    ("none".into(), "None".into()),
                    ("own".into(), "Own Activities".into()),
                    ("all".into(), "All Activities".into()),
                ]),
            )
            .string("KPI Provider Visibility")
            .default(v!("own"))
            .help(
                "Whether this type of activity should be displayed in the KPI Provider API.\n\
                 None: never display this type of activity\n\
                 Own Activities: the synchronization user will only count their own activities of this type\n\
                 All Activities: the synchronization user will count all the activities of this type, whatever their owner",
            ),
            // Fields for display purpose only
            FieldDef::selection("initial_res_model", SelectionSpec::Method("_get_model_selection"))
                .string("Initial model")
                .compute("_compute_initial_res_model")
                .store(false)
                .help(
                    "Technical field to keep track of the model at the start of editing \
                     to support UX related behaviour",
                ),
            FieldDef::boolean("res_model_change").string("Model has change").default(v!(false)).store(false),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_model_selection", _get_model_selection),
            // @api.constrains('res_model')
            Method::new("_check_activity_type_res_model", _check_activity_type_res_model).constrains(&["res_model"]),
            // @api.onchange('res_model')
            Method::new("_onchange_res_model", _onchange_res_model).onchange(&["res_model"]),
            Method::new("_compute_initial_res_model", _compute_initial_res_model),
            // @api.depends('delay_unit', 'delay_count')
            Method::new("_compute_delay_label", _compute_delay_label).depends(&["delay_unit", "delay_count"]),
            Method::new("write", write),
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_except_todo", _unlink_except_todo).ondelete(false),
            Method::new("action_archive", action_archive),
            Method::new("unlink", unlink),
            Method::new("_get_date_deadline", _get_date_deadline),
            // @api.model
            Method::new("_get_model_info_by_xmlid", _get_model_info_by_xmlid).model(),
        ]
    }
}

method! {
    /// `_get_model_selection(self)` (mail_activity_type.py:20): the selection
    /// of the models using mail threads.
    pub async fn _get_model_selection(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.env['ir.model'].sudo().search(
        //          ['&', ('is_mail_thread', '=', True), ('transient', '=', False)])`
        let models = recs
            .model("ir.model")
            .sudo(true)
            .search(
                &v!([v!("&"), v!(["is_mail_thread", "=", true]), v!(["transient", "=", false])]),
                0,
                None,
                None,
            )
            .await?;
        let mut selection = Vec::with_capacity(models.len());
        for model in models.iter() {
            // Python: `(model.model, model.name)`
            selection.push((model.get("model").await?.to_string(), model.get("name").await?.to_string()));
        }
        Ok(Ret::Value(Value::from_vec(
            selection.into_iter().map(|(value, label)| v!([value, label])).collect::<Vec<_>>(),
        )))
    }
}

method! {
    /// `_check_activity_type_res_model(self)` (mail_activity_type.py:84),
    /// `@api.constrains('res_model')`.
    pub async fn _check_activity_type_res_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.env['mail.activity.plan.template'].search(
        //          [('activity_type_id', 'in', self.ids)])._check_activity_type_res_model()`
        let templates = recs
            .model("mail.activity.plan.template")
            .search(&v!([v!(["activity_type_id", "in", ids_value_list(recs)?])]), 0, None, None)
            .await?;
        templates.call("_check_activity_type_res_model", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_res_model(self)` (mail_activity_type.py:89),
    /// `@api.onchange('res_model')`.
    pub async fn _onchange_res_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let res_model = recs.get("res_model").await?;
        // Python: `self.mail_template_ids = self.sudo().mail_template_ids.filtered(
        //          lambda template: template.model_id.model == self.res_model)`
        let templates = recs.sudo(true).recs("mail_template_ids").await?;
        let matching = templates
            .filtered(|template| {
                let res_model = res_model.clone();
                Box::pin(async move {
                    Ok(template.recs("model_id").await?.get("model").await? == res_model)
                })
            })
            .await?;
        recs.set("mail_template_ids", rec_ids_value(&matching)?).await?;
        // Python: `self.res_model_change = self.initial_res_model and self.initial_res_model != self.res_model`
        let initial_res_model = recs.get("initial_res_model").await?;
        let res_model_change = initial_res_model.is_truthy() && initial_res_model != recs.get("res_model").await?;
        recs.set("res_model_change", Value::Bool(res_model_change)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_initial_res_model(self)` (mail_activity_type.py:94).
    pub async fn _compute_initial_res_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for activity_type in recs.iter() {
            // Python: `activity_type.initial_res_model = activity_type.res_model`
            let res_model = activity_type.get("res_model").await?;
            activity_type.set("initial_res_model", res_model).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_delay_label(self)` (mail_activity_type.py:99),
    /// `@api.depends('delay_unit', 'delay_count')`.
    pub async fn _compute_delay_label(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `selection_description_values = {
        //          e[0]: e[1] for e in self._fields['delay_unit']._description_selection(self.env)}`
        let delay_unit_field = recs.class().get_field("delay_unit")?.clone();
        let selection_description_values: Vec<(String, String)> =
            selection_description_selection(&delay_unit_field, recs).await?;
        for activity_type in recs.iter() {
            let delay_unit = activity_type.get("delay_unit").await?.to_string();
            // Python: `selection_description_values[activity_type.delay_unit]` — a
            // missing key is a KeyError-like internal error
            let unit = selection_description_values
                .iter()
                .find(|(value, _)| value == &delay_unit)
                .map(|(_, label)| label.clone())
                .ok_or_else(|| {
                    OdooError::internal(format!("delay_unit has no selection value {delay_unit:?}"))
                })?;
            // Python: `activity_type.delay_label = '%s %s' % (activity_type.delay_count, unit)`
            let delay_count = activity_type.get("delay_count").await?.to_string();
            activity_type.set("delay_label", Value::from(format!("{delay_count} {unit}"))).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `write(self, vals)` (mail_activity_type.py:106): protect some master
    /// types against model change when they are used as default in apps, in
    /// business flows, plans, ...
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_value: Value = p.get("vals", Value::Null)?;
        p.done()?;
        let vals = Object::from_value(&vals_value)?;
        if let Some(res_model) = vals.get("res_model") {
            // Python: `xmlid_to_model = {xmlid: info['res_model']
            //          for xmlid, info in self._get_model_info_by_xmlid().items()}`
            let model_info = ret_value(recs.call("_get_model_info_by_xmlid", &[], &Object::new()).await?, "_get_model_info_by_xmlid")?;
            let mut modified = recs.browse(());
            for (xml_id, info) in model_info.as_object().unwrap_or(&Object::new()).iter() {
                // Python: `activity_type = self.env.ref(xml_id, raise_if_not_found=False)`
                let activity_type = recs.env().ref_(xml_id, false).await?;
                let Some(activity_type) = activity_type else { continue };
                // Python: `if activity_type and (vals['res_model'] or False) != (model or False)
                //          and activity_type in self`
                // beware '' and False for void res_model
                let info_res_model = or_false(&obj_get(info, "res_model"));
                if or_false(res_model) != info_res_model && recs.contains(&activity_type)? {
                    modified = modified.concat_one(&activity_type)?;
                }
            }
            if !modified.is_empty() {
                // Python: `_('You cannot modify %(activities_names)s target model as they
                //          are are required in various apps.', activities_names=...)`
                let mut names: Vec<String> = Vec::with_capacity(modified.len());
                for act in modified.iter() {
                    names.push(act.get("name").await?.to_string());
                }
                return Err(OdooError::user(format!(
                    "You cannot modify {} target model as they are are required in various apps.",
                    names.join(", "),
                )));
            }
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_unlink_except_todo(self)` (mail_activity_type.py:127),
    /// `@api.ondelete(at_uninstall=False)`.
    pub async fn _unlink_except_todo(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut master_data = recs.browse(());
        // Python: `for xml_id in [xmlid for xmlid, info in self._get_model_info_by_xmlid().items()
        //          if info['unlink'] is False]`
        let model_info = ret_value(recs.call("_get_model_info_by_xmlid", &[], &Object::new()).await?, "_get_model_info_by_xmlid")?;
        for (xml_id, info) in model_info.as_object().unwrap_or(&Object::new()).iter() {
            if !obj_get(info, "unlink").is_truthy() {
                // Python: `activity_type = self.env.ref(xml_id, raise_if_not_found=False)`
                let activity_type = recs.env().ref_(xml_id, false).await?;
                let Some(activity_type) = activity_type else { continue };
                if recs.contains(&activity_type)? {
                    master_data = master_data.concat_one(&activity_type)?;
                }
            }
        }
        if !master_data.is_empty() {
            // Python: `_('You cannot delete %(activity_names)s as it is required in various apps.',
            //          activity_names=...)`
            let mut names: Vec<String> = Vec::with_capacity(master_data.len());
            for act in master_data.iter() {
                names.push(act.get("name").await?.to_string());
            }
            return Err(OdooError::user(format!(
                "You cannot delete {} as it is required in various apps.",
                names.join(", "),
            )));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `action_archive(self)` (mail_activity_type.py:140).
    pub async fn action_archive(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if self.env.ref('mail.mail_activity_data_todo') in self:`
        let todo_type = recs.env().ref_("mail.mail_activity_data_todo", true).await?;
        if let Some(todo_type) = todo_type {
            if recs.contains(&todo_type)? {
                return Err(OdooError::user(
                    "The 'To-Do' activity type is used to create reminders from the top bar menu and \
                     the command palette. Consequently, it cannot be archived or deleted.",
                ));
            }
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `unlink(self)` (mail_activity_type.py:145): when removing an activity
    /// type, put activities into a Todo.
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `todo_type = self.env.ref('mail.mail_activity_data_todo')`
        let todo_type = recs.env().ref_("mail.mail_activity_data_todo", true).await?;
        let todo_id = match todo_type {
            Some(todo_type) if !todo_type.is_empty() => db_id(&todo_type.id()?)?,
            // Python: `env.ref` raises on a missing xml id (`raise_if_not_found`)
            _ => return Err(OdooError::internal("No record found for mail.mail_activity_data_todo")),
        };
        // Python: `self.env['mail.activity'].search(
        //          [('activity_type_id', 'in', self.ids)]).write({'activity_type_id': todo_type.id})`
        let activities = recs
            .model("mail.activity")
            .search(&v!([v!(["activity_type_id", "in", ids_value_list(recs)?])]), 0, None, None)
            .await?;
        activities.write(vals! {"activity_type_id": todo_id}).await?;
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_get_date_deadline(self)` (mail_activity_type.py:153): return the
    /// activity deadline computed from today or from activity_previous_deadline
    /// context variable.
    pub async fn _get_date_deadline(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let delay_from = recs.get("delay_from").await?;
        let previous_deadline = recs.env().context().opt::<Value>("activity_previous_deadline")?;
        // Python: `if self.delay_from == 'previous_activity' and
        //          self.env.context.get('activity_previous_deadline'):`
        let base: NaiveDate = if delay_from == v!("previous_activity") && previous_deadline.as_ref().is_some_and(Value::is_truthy)
        {
            // Python: `base = fields.Date.from_string(self.env.context.get('activity_previous_deadline'))`
            date_from_string(previous_deadline.as_ref().expect("checked above"))?
                .ok_or_else(|| OdooError::internal("activity_previous_deadline is not a date"))?
        } else {
            // Python: `base = fields.Date.context_today(self)`
            date_context_today(recs, None).await?
        };
        let delay_unit = recs.get("delay_unit").await?.to_string();
        let delay_count = recs.get("delay_count").await?.to_i64().unwrap_or_default();
        // Python: `return base + relativedelta(**{self.delay_unit: self.delay_count})`
        let delta = match delay_unit.as_str() {
            "days" => RelativeDelta::days(delay_count),
            "weeks" => RelativeDelta::weeks(delay_count),
            "months" => RelativeDelta::months(delay_count),
            other => return Err(OdooError::internal(format!("Invalid delay unit {other:?}"))),
        };
        Ok(Ret::Value(Value::from(add(base, delta)?)))
    }
}

method! {
    /// `_get_model_info_by_xmlid(self)` (mail_activity_type.py:163): get model
    /// info based on xml ids.
    pub async fn _get_model_info_by_xmlid(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(Value::Object(vals! {
            // generic call, used notably in VOIP, ... no unlink, necessary for VOIP
            "mail.mail_activity_data_call": Value::Object(vals! {"res_model": false, "unlink": false}),
            // generic meeting, used in calendar, hr, ... no unlink, necessary for appointment, appraisals
            "mail.mail_activity_data_meeting": Value::Object(vals! {"res_model": false, "unlink": false}),
            // generic todo, used in plans, ... no unlink, basic generic fallback data
            "mail.mail_activity_data_todo": Value::Object(vals! {"res_model": false, "unlink": false}),
            // generic upload, used in documents, accounting, ...
            "mail.mail_activity_data_upload_document": Value::Object(vals! {"res_model": false, "unlink": true}),
            // generic warning, used in plans, business flows, ...
            "mail.mail_activity_data_warning": Value::Object(vals! {"res_model": false, "unlink": true}),
        })))
    }
}

/// `info.get(key) or False`: the key of an info dict of
/// `_get_model_info_by_xmlid`, as a `Value`.
fn obj_get(info: &Value, key: &str) -> Value {
    info.as_object().and_then(|object| object.get(key)).cloned().unwrap_or(Value::Bool(false))
}

/// The classes of this Python file, in the file order.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(MailActivityType)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_and_fields_match_the_python_definitions() {
        let activity_type = MailActivityType;
        assert_eq!(activity_type.module(), "mail");
        let meta = activity_type.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.activity.type"));
        assert_eq!(meta.description.as_deref(), Some("Activity Type"));
        assert_eq!(meta.order.as_deref(), Some("sequence, id"));
        assert_eq!(meta.rec_name.as_deref(), Some("name"));

        let fields = activity_type.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name", "summary", "sequence", "active", "create_uid", "delay_count", "delay_unit",
                "delay_label", "delay_from", "icon", "decoration_type", "res_model",
                "suggested_next_type_id", "previous_type_ids", "category", "mail_template_ids",
                "default_user_id", "default_role_id", "default_note", "kpi_provider_visibility",
                "initial_res_model", "res_model_change",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // name: translate=True
        assert!(field("name").is_translated());
        // create_uid: the log-access many2one redefined with index=True
        assert_eq!(field("create_uid").index, Some(odoo_orm::fields::IndexSpec::BTree));
        // previous_type_ids: the explicit rel table of the Python
        let previous = field("previous_type_ids");
        assert_eq!(
            match &previous.args {
                odoo_orm::fields::FieldArgs::Many2many { relation, column1, column2, .. } => {
                    Some((relation.clone(), column1.clone(), column2.clone()))
                }
                _ => None,
            },
            Some((
                Some("mail_activity_rel".to_string()),
                Some("recommended_id".to_string()),
                Some("activity_id".to_string()),
            )),
        );
        // initial_res_model: display-purpose, not stored, dynamic selection
        let initial = field("initial_res_model");
        assert_eq!(initial.store, Some(false));
        assert_eq!(initial.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_initial_res_model"));
        // res_model_change: display-purpose, not stored
        assert_eq!(field("res_model_change").store, Some(false));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailActivityType.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_get_model_selection",
                "_check_activity_type_res_model",
                "_onchange_res_model",
                "_compute_initial_res_model",
                "_compute_delay_label",
                "write",
                "_unlink_except_todo",
                "action_archive",
                "unlink",
                "_get_date_deadline",
                "_get_model_info_by_xmlid",
            ]
        );
        let flags_of = |name: &str| {
            methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        // @api.constrains('res_model')
        assert_eq!(flags_of("_check_activity_type_res_model").constrains, vec!["res_model"]);
        // @api.onchange('res_model')
        assert_eq!(flags_of("_onchange_res_model").onchange, vec!["res_model"]);
        // @api.ondelete(at_uninstall=False)
        assert_eq!(flags_of("_unlink_except_todo").ondelete.map(|flag| flag.at_uninstall), Some(false));
        // @api.model
        assert!(flags_of("_get_model_info_by_xmlid").model);
        // @api.depends('delay_unit', 'delay_count')
        assert_eq!(flags_of("_compute_delay_label").depends, vec!["delay_unit", "delay_count"]);
    }

    #[test]
    fn test_defs_lists_the_activity_type() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(names, vec![Some("mail.activity.type".to_string())]);
    }
}
