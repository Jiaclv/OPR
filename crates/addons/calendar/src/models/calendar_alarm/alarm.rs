//! Port of `odoo/addons/calendar/models/calendar_alarm.py` (unit
//! calendar-mdl-calendar_alarm): `CalendarAlarm` (`calendar.alarm`).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_orm::records::Records;

/// `class CalendarAlarm(models.Model)` (calendar_alarm.py:7).
pub struct CalendarAlarm;

impl CalendarAlarm {
    /// The class attribute
    /// `_interval_selection = {'minutes': 'Minutes', 'hours': 'Hours', 'days': 'Days'}`
    /// (calendar_alarm.py:11). The port keeps it as an associated constant.
    pub const INTERVAL_SELECTION: [(&'static str, &'static str); 3] =
        [("minutes", "Minutes"), ("hours", "Hours"), ("days", "Days")];
}

impl ModelDef for CalendarAlarm {
    fn module(&self) -> &'static str {
        "calendar"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("calendar.alarm") // _name
            .description("Event Alarm") // _description
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Name").translate(true).required(true),
            FieldDef::selection(
                "alarm_type",
                SelectionSpec::Static(vec![
                    ("notification".into(), "Notification".into()),
                    ("email".into(), "Email".into()),
                ]),
            )
            .string("Type")
            .required(true)
            .default(v!("email")),
            FieldDef::integer("duration").string("Remind Before").required(true).default(v!(1)),
            FieldDef::selection(
                "interval",
                // Python: `list(_interval_selection.items())`
                SelectionSpec::Static(
                    Self::INTERVAL_SELECTION
                        .iter()
                        .map(|(key, label)| (key.to_string(), label.to_string()))
                        .collect(),
                ),
            )
            .string("Unit")
            .required(true)
            .default(v!("hours")),
            FieldDef::integer("duration_minutes")
                .string("Duration in minutes")
                .store(true)
                .search("_search_duration_minutes")
                .compute("_compute_duration_minutes"),
            FieldDef::many2one("mail_template_id", "mail.template")
                .string("Email Template")
                .domain(v!([v!(["model", "in", v!(["calendar.attendee"])])]))
                .compute("_compute_mail_template_id")
                .readonly(false)
                .store(true)
                .help("Template used to render mail reminder content."),
            FieldDef::text("body").string("Additional Message").help(
                "Additional message that would be sent with the notification for the reminder",
            ),
            FieldDef::boolean("notify_responsible")
                .string("Notify Responsible")
                .help("When activated, the event organizer will also receive this reminder.")
                .default(v!(false)),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends('interval', 'duration')
            Method::new("_compute_duration_minutes", _compute_duration_minutes).depends(&["interval", "duration"]),
            // @api.depends('alarm_type', 'mail_template_id')
            Method::new("_compute_mail_template_id", _compute_mail_template_id)
                .depends(&["alarm_type", "mail_template_id"]),
            Method::new("_search_duration_minutes", _search_duration_minutes),
            // @api.onchange('duration', 'interval', 'alarm_type', 'notify_responsible')
            Method::new("_onchange_duration_interval", _onchange_duration_interval)
                .onchange(&["duration", "interval", "alarm_type", "notify_responsible"]),
        ]
    }
}

method! {
    /// `_compute_duration_minutes(self)` (calendar_alarm.py:32),
    /// `@api.depends('interval', 'duration')`.
    pub async fn _compute_duration_minutes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for alarm in recs.iter() {
            let interval = alarm.get("interval").await?.to_string();
            let duration = alarm.get("duration").await?.to_i64().unwrap_or_default();
            let duration_minutes = match interval.as_str() {
                "minutes" => duration,
                "hours" => duration * 60,
                "days" => duration * 60 * 24,
                _ => 0,
            };
            alarm.set("duration_minutes", Value::Int(duration_minutes)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_mail_template_id(self)` (calendar_alarm.py:44),
    /// `@api.depends('alarm_type', 'mail_template_id')`.
    pub async fn _compute_mail_template_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for alarm in recs.iter() {
            let alarm_type = alarm.get("alarm_type").await?.to_string();
            let mail_template_id = alarm.get("mail_template_id").await?;
            let template_id = if alarm_type == "email" && !mail_template_id.is_truthy() {
                // Python: `self.env['ir.model.data']._xmlid_to_res_id(
                //     'calendar.calendar_template_meeting_reminder')`
                super::ret_value(
                    recs
                        .model("ir.model.data")
                        .call(
                            "_xmlid_to_res_id",
                            &[v!("calendar.calendar_template_meeting_reminder")],
                            &Object::new(),
                        )
                        .await?,
                    "ir.model.data._xmlid_to_res_id",
                )?
            } else if alarm_type != "email" || !mail_template_id.is_truthy() {
                Value::Bool(false)
            } else {
                // neither branch fired: the value is kept (Python assigns
                // nothing on this path — unreachable with the two branches
                // above, kept for the shape)
                mail_template_id.clone()
            };
            alarm.set("mail_template_id", template_id).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_duration_minutes(self, operator, value)` (calendar_alarm.py:51).
    pub async fn _search_duration_minutes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        use odoo_orm::domains::{CondValue, Domain};
        if operator == "in" {
            // recursive call with operator '=' — through the method chain,
            // like the Python virtual call
            let mut domains = Vec::new();
            for v in value.as_slice().unwrap_or_default() {
                let domain_value = super::ret_value(
                    recs.call("_search_duration_minutes", &[v!("="), v.clone()], &Object::new()).await?,
                    "_search_duration_minutes",
                )?;
                domains.push(Domain::new_internal(&domain_value)?);
            }
            let domain = Domain::or_all(domains);
            return Ok(Ret::Value(Value::from_vec(domain.iter_legacy())));
        } else if operator == "=" {
            if !value.is_truthy() {
                let domain = Domain::condition("duration", "=", CondValue::Value(Value::Bool(false)));
                return Ok(Ret::Value(Value::from_vec(domain.iter_legacy())));
            }
        } else if !matches!(operator.as_str(), ">=" | "<=" | "<" | ">") {
            // Python: `return NotImplemented` — the domain machinery retries
            // with the inverse operator on the NotImplementedError
            return Err(OdooError::internal("NotImplementedError"));
        }
        let minutes = super::py_f64(&value, "duration_minutes")?;
        Ok(Ret::Value(v!([
            v!("|"), v!("|"),
            v!("&"), v!(["interval", "=", "minutes"]), v!(["duration", operator.clone(), value.clone()]),
            v!("&"), v!(["interval", "=", "hours"]), v!(["duration", operator.clone(), minutes / 60.0]),
            v!("&"), v!(["interval", "=", "days"]), v!(["duration", operator.clone(), minutes / 60.0 / 24.0]),
        ])))
    }
}

method! {
    /// `_onchange_duration_interval(self)` (calendar_alarm.py:68),
    /// `@api.onchange('duration', 'interval', 'alarm_type', 'notify_responsible')`.
    pub async fn _onchange_duration_interval(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let notify_responsible = recs.get("notify_responsible").await?;
        let alarm_type = recs.get("alarm_type").await?.to_string();
        if notify_responsible.is_truthy() && matches!(alarm_type.as_str(), "email" | "notification") {
            recs.set("notify_responsible", false).await?;
        }
        // Python: `display_interval = self._interval_selection.get(self.interval, '')`
        let interval = recs.get("interval").await?.to_string();
        let display_interval = CalendarAlarm::INTERVAL_SELECTION
            .iter()
            .find(|(key, _)| *key == interval.as_str())
            .map(|(_, label)| *label)
            .unwrap_or("");
        // Python: `self._fields['alarm_type']._description_selection(self.env)` —
        // the label of the alarm_type value in its selection
        let display_alarm_type = selection_description_label(recs, "alarm_type", &alarm_type)?;
        let duration = recs.get("duration").await?.to_string();
        let mut name = format!("{display_alarm_type} - {duration} {display_interval}");
        if recs.get("notify_responsible").await?.is_truthy() {
            name.push_str(" - Notify Responsible");
        }
        recs.set("name", name).await?;
        Ok(Ret::None)
    }
}

/// `_description_selection(env)` of a selection field: the label of ``value``
/// in the field's selection (the static list of this unit's field; an empty
/// label when the value is not in it). Python falls back on `''` too
/// (`.get(self.alarm_type, '')`).
fn selection_description_label(recs: &Records, field_name: &str, value: &str) -> OdooResult<String> {
    use odoo_orm::fields::{FieldArgs, SelectionSpec};
    let field = recs.class().get_field(field_name)?;
    let Some(label) = (match &field.args {
        FieldArgs::Selection { selection: Some(SelectionSpec::Static(pairs)), .. } => pairs
            .iter()
            .find(|(key, _)| key == value)
            .map(|(_, label)| label.clone()),
        _ => None,
    }) else {
        return Ok(String::new());
    };
    Ok(label)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::identifiers::Id;
    use odoo_orm::method::MethodFn;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    use super::*;

    /// The `MethodFn` of a registered method of the model.
    fn fn_of(name: &str) -> MethodFn {
        CalendarAlarm.methods().into_iter().find(|m| m.name == name).unwrap().func
    }

    /// A fresh `MethodCtx` positioned on a single-method chain: enough for the
    /// method bodies that never call `super()`.
    fn no_ctx() -> MethodCtx {
        MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0)
    }

    /// The meta, fields and methods of the class match the Python file.
    #[test]
    fn test_meta_fields_and_methods_match_the_python_definitions() {
        let def = CalendarAlarm;
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("calendar.alarm"));
        assert_eq!(meta.description.as_deref(), Some("Event Alarm"));

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name",
                "alarm_type",
                "duration",
                "interval",
                "duration_minutes",
                "mail_template_id",
                "body",
                "notify_responsible",
            ]
        );
        let name = fields.iter().find(|f| f.name == "name").unwrap();
        assert!(name.required == Some(true) && name.is_translated());
        let alarm_type = fields.iter().find(|f| f.name == "alarm_type").unwrap();
        assert!(
            matches!(&alarm_type.default, Some(odoo_orm::fields::MethodSpec::Static(value)) if value == &v!("email")),
            "the alarm_type default should be the constant 'email'"
        );
        let duration_minutes = fields.iter().find(|f| f.name == "duration_minutes").unwrap();
        assert_eq!(duration_minutes.store, Some(true));
        assert_eq!(
            duration_minutes.search.as_ref().and_then(|s| s.as_name()),
            Some("_search_duration_minutes")
        );
        let mail_template = fields.iter().find(|f| f.name == "mail_template_id").unwrap();
        assert_eq!(mail_template.args.comodel(), Some("mail.template"));
        assert_eq!(mail_template.readonly, Some(false));

        let methods = def.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_duration_minutes",
                "_compute_mail_template_id",
                "_search_duration_minutes",
                "_onchange_duration_interval",
            ]
        );
        let compute = methods.iter().find(|m| m.name == "_compute_duration_minutes").unwrap();
        assert_eq!(compute.flags.depends, vec!["interval", "duration"]);
        let onchange = methods.iter().find(|m| m.name == "_onchange_duration_interval").unwrap();
        assert_eq!(onchange.flags.onchange, vec!["duration", "interval", "alarm_type", "notify_responsible"]);
    }

    /// A registry with a bare `calendar.alarm` class on the null cursor; the
    /// unit's methods ride on top of the base ones. The `name` field loses its
    /// `translate` in the fixture (the translated write needs `res.lang`, not
    /// ported yet) and the log-access columns are skipped.
    fn test_env() -> Environment {
        let mut registry = Registry::init("calendar_alarm_test", Vec::new());
        let mut meta = CalendarAlarm.meta();
        meta.log_access = false;
        let mut class = ModelClass::new("calendar.alarm", meta);
        let mut fields = vec![FieldDef::id(), FieldDef::char("display_name")];
        fields.extend(CalendarAlarm.fields());
        for field in fields.iter_mut() {
            if field.name == "name" {
                field.args = odoo_orm::fields::FieldArgs::Char { translate: None, trim: None, size: None };
            }
        }
        for field in fields {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("calendar.alarm", &name);
            class.fields.insert(name, field);
        }
        let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
        for method in CalendarAlarm.methods().into_iter().chain(odoo_orm::models::base_model_methods()) {
            let name = method.name.to_string();
            match chains.iter_mut().find(|(existing, _)| *existing == name) {
                Some((_, methods)) => methods.push(method),
                None => chains.push((name, vec![method])),
            }
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("calendar.alarm", Arc::new(class));
        Environment::null_cursor(Arc::new(registry))
    }

    /// An alarm record with cached values.
    async fn alarm(env: &Environment, id: i64, values: Object) -> Records {
        let recs = env.model("calendar.alarm").browse(vec![Id::Db(id)]);
        recs.update_cache(values, false).await.unwrap();
        recs
    }

    #[tokio::test]
    async fn test_compute_duration_minutes_scales_the_interval() {
        let env = test_env();
        let cases = [
            (1, "minutes", 45, 45),
            (2, "hours", 2, 120),
            (3, "days", 1, 1440),
            (4, "", 7, 0),
        ];
        for (id, interval, duration, expected) in cases {
            let recs = alarm(&env, id, vals! {"interval": interval, "duration": duration}).await;
            fn_of("_compute_duration_minutes")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap();
            assert_eq!(
                recs.get("duration_minutes").await.unwrap(),
                v!(expected),
                "interval {interval:?} duration {duration}"
            );
        }
    }

    #[tokio::test]
    async fn test_search_duration_minutes_domain_shapes() {
        let env = test_env();
        let recs = env.model("calendar.alarm");

        // '=' with a truthy value: the three nested '& (' interval, duration)'
        // — the value crosses as the caller gave it (Python keeps the raw
        // `value` in the minutes leaf)
        let domain = super::super::ret_value(
            fn_of("_search_duration_minutes")(&recs, &[v!("="), v!(90)], &Object::new(), &mut no_ctx())
                .await
                .unwrap(),
            "_search_duration_minutes",
        )
        .unwrap();
        assert_eq!(
            domain,
            v!([
                v!("|"), v!("|"),
                v!("&"), v!(["interval", "=", "minutes"]), v!(["duration", "=", 90]),
                v!("&"), v!(["interval", "=", "hours"]), v!(["duration", "=", 1.5]),
                v!("&"), v!(["interval", "=", "days"]), v!(["duration", "=", 0.0625]),
            ])
        );

        // '=' with a falsy value: duration = False
        let domain = super::super::ret_value(
            fn_of("_search_duration_minutes")(&recs, &[v!("="), v!(0)], &Object::new(), &mut no_ctx())
                .await
                .unwrap(),
            "_search_duration_minutes",
        )
        .unwrap();
        assert_eq!(domain, v!([v!(["duration", "=", false])]));

        // '>': the same three-way list
        let domain = super::super::ret_value(
            fn_of("_search_duration_minutes")(&recs, &[v!(">"), v!(60)], &Object::new(), &mut no_ctx())
                .await
                .unwrap(),
            "_search_duration_minutes",
        )
        .unwrap();
        assert_eq!(
            domain,
            v!([
                v!("|"), v!("|"),
                v!("&"), v!(["interval", "=", "minutes"]), v!(["duration", ">", 60]),
                v!("&"), v!(["interval", "=", "hours"]), v!(["duration", ">", 1.0]),
                v!("&"), v!(["interval", "=", "days"]), v!(["duration", ">", 0.041666666666666664]),
            ])
        );

        // 'not in': Python returns NotImplemented and the domain machinery
        // retries with the inverse operator; the port raises the same
        // internal error
        let err = fn_of("_search_duration_minutes")(&recs, &[v!("not in"), v!([1])], &Object::new(), &mut no_ctx())
            .await
            .unwrap_err();
        assert_eq!(format!("{err}"), "NotImplementedError");
    }

    #[tokio::test]
    async fn test_search_duration_minutes_in_expands_to_ors() {
        let env = test_env();
        let recs = env.model("calendar.alarm");
        let domain = super::super::ret_value(
            fn_of("_search_duration_minutes")(&recs, &[v!("in"), v!([0, 60])], &Object::new(), &mut no_ctx())
                .await
                .unwrap(),
            "_search_duration_minutes",
        )
        .unwrap();
        // Domain.OR of the '=' results — `DomainOr.apply` flattens the nested
        // OR of the 60-minute '=' result, giving one flat OR chain
        assert_eq!(
            domain,
            v!([
                v!("|"), v!("|"), v!("|"),
                v!(["duration", "=", false]),
                v!("&"), v!(["interval", "=", "minutes"]), v!(["duration", "=", 60]),
                v!("&"), v!(["interval", "=", "hours"]), v!(["duration", "=", 1.0]),
                v!("&"), v!(["interval", "=", "days"]), v!(["duration", "=", 0.041666666666666664]),
            ])
        );
    }

    #[tokio::test]
    async fn test_onchange_duration_interval_builds_the_name() {
        let env = test_env();
        let recs = alarm(
            &env,
            1,
            vals! {"duration": 2, "interval": "hours", "alarm_type": "email", "notify_responsible": false},
        )
        .await;
        fn_of("_onchange_duration_interval")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap();
        assert_eq!(recs.get("name").await.unwrap(), v!("Email - 2 Hours"));

        // a notify_responsible email alarm is reset and keeps the plain name
        let recs = alarm(
            &env,
            2,
            vals! {"duration": 1, "interval": "days", "alarm_type": "notification", "notify_responsible": true},
        )
        .await;
        fn_of("_onchange_duration_interval")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap();
        assert_eq!(recs.get("notify_responsible").await.unwrap(), v!(false));
        assert_eq!(recs.get("name").await.unwrap(), v!("Notification - 1 Days"));

        // an interval outside the selection displays empty
        let recs = alarm(
            &env,
            3,
            vals! {"duration": 5, "interval": "weeks", "alarm_type": "unknown", "notify_responsible": false},
        )
        .await;
        fn_of("_onchange_duration_interval")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap();
        assert_eq!(recs.get("name").await.unwrap(), v!(" - 5 "));
    }
}
