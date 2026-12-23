//! Port of `odoo/addons/mail/models/mail_tracking_duration_mixin.py` (unit
//! mail-mdl-mail_thread_blacklist): `MailTrackingDurationMixin`
//! (`mail.tracking.duration.mixin`) — the mixin computing the time a record
//! has spent in each value a many2one field can take, and the rotting search.
//!
//! The Python methods read the `_track_duration_field` class attribute of the
//! child model (e.g. `crm.lead._track_duration_field = 'stage_id'`); the port
//! has no slot for Python class attributes yet, so those reads stay `todo!()`
//! (see the status file).

use chrono::TimeDelta;
use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::Domain;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_orm::query::Query;
use odoo_tools::sql::{SqlArg, SQL};

use super::{ids_of_value, ret_value};

/// `class MailTrackingDurationMixin(models.AbstractModel)` (mail_tracking_duration_mixin.py:9):
/// mixin to compute the time a record has spent in each value a many2one
/// field can take.
pub struct MailTrackingDurationMixin;

impl ModelDef for MailTrackingDurationMixin {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["mail.thread".into()], // _inherit
            ..ModelMeta::new("mail.tracking.duration.mixin") // _name
                .description("Mixin to compute the time a record has spent in each value a many2one field can take") // _description
                .abstract_() // models.AbstractModel
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::json("duration_tracking")
                .string("Status time")
                .compute("_compute_duration_tracking")
                .store(true)
                .help("JSON that maps ids from a many2one field to seconds spent"),
            // The rotting feature enables resources to mark themselves as
            // stale if enough time has passed since their stage was last
            // updated. Consult _is_rotting_feature_enabled() documentation for
            // configuration instructions
            FieldDef::integer("rotting_days")
                .string("Days Rotting")
                .help("Day count since this resource was last updated")
                .compute("_compute_rotting"),
            FieldDef::boolean("is_rotting")
                .string("Rotting")
                .compute("_compute_rotting")
                .search("_search_is_rotting"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends(lambda self: [self._track_duration_field]) — the
            // lambda needs the `_track_duration_field` class attribute of the
            // child model; the port registers no static depends (see the
            // status file)
            Method::new("_compute_duration_tracking", _compute_duration_tracking),
            Method::new("_is_rotting_feature_enabled", _is_rotting_feature_enabled),
            Method::new("_get_rotting_depends_fields", _get_rotting_depends_fields),
            Method::new("_get_rotting_domain", _get_rotting_domain),
            // @api.depends(lambda self: self._get_rotting_depends_fields()) —
            // a dynamic depends as well
            Method::new("_compute_rotting", _compute_rotting),
            Method::new("_search_is_rotting", _search_is_rotting),
        ]
    }
}

method! {
    /// `_compute_duration_tracking(self)` (mail_tracking_duration_mixin.py:27):
    /// track how long a record stays in different stages.
    ///
    /// This method calculates elapsed time since the last stage change and
    /// stores the information in the `duration_tracking` dictionary.
    ///
    /// The dictionary keys are:
    ///
    /// *   d (datetime):
    ///         The exact UTC datetime the record added the current state.
    /// *   s (stage id):
    ///         The unique ID of the *current* stage the record is in.
    ///
    /// <stage_id> (int):
    ///         A running total of accumulated time (in minutes) spent in
    ///         previous states, mapping stage IDs to minutes.
    ///
    /// Example:
    ///     {"d":"2025-11-21 15:34:28","s":3, "1":172814,"2":86401 , '0': 12 }
    // The ported code after the `_track_duration_field` todo stays visible for
    // the integrator.
    #[allow(unreachable_code)]
    pub async fn _compute_duration_tracking(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let now = recs.env().cr().now().await?;
        for record in recs.iter() {
            // Python: `duration_dict = record.duration_tracking or {}`
            let duration_value = record.get("duration_tracking").await?;
            let mut duration_dict: Object = match duration_value {
                value if !value.is_truthy() => Object::new(),
                Value::Object(object) => object.clone(),
                other => {
                    return Err(OdooError::internal(format!(
                        "duration_tracking should be a dict, got {other}"
                    )))
                }
            };
            // Python: `last_stage_id = duration_dict.get('s')` — None when the
            // key is missing or json null
            let last_stage_id = duration_dict.get("s").filter(|stage| !stage.is_null()).cloned();
            // Python: `if last_stage_id is not None and duration_dict.get('d'):`
            if last_stage_id.is_some() && duration_dict.get("d").is_some_and(Value::is_truthy) {
                // Python: `old_update = fields.Datetime.to_datetime(duration_dict['d'])`
                let d_value = duration_dict.get("d").expect("checked above").clone();
                let old_update = match d_value {
                    Value::Datetime(datetime) => datetime,
                    other => odoo::value::parse_datetime(&other.to_string()).ok_or_else(|| {
                        OdooError::internal(format!("Invalid datetime value {other}"))
                    })?,
                };
                // Python: `duration_dict[str(last_stage_id)] =
                //          duration_dict.get(str(last_stage_id), 0) +
                //          int((now - old_update) / timedelta(minutes=1))`
                let last_stage_key = last_stage_id.expect("checked above").to_string();
                let accumulated = match duration_dict.get(&last_stage_key) {
                    Some(value) if !value.is_null() => value.clone(),
                    _ => v!(0),
                };
                let minutes = ((now - old_update).num_microseconds().unwrap_or(0) as f64 / 60_000_000.0).trunc() as i64;
                let new_total = match accumulated {
                    Value::Int(left) => Value::Int(left + minutes),
                    _ => Value::Float(accumulated.as_f64().unwrap_or(0.0) + minutes as f64),
                };
                duration_dict.insert(last_stage_key, new_total);
            }
            // Python: `duration_dict['s'] = record[record._track_duration_field].id or 0`
            // — `record._track_duration_field` is a class attribute of the
            // child model (crm.lead...); the port has no slot for Python class
            // attributes yet
            let stage_id: Value = todo!(
                "TODO(port): mail_tracking_duration_mixin.py:56 reads the `_track_duration_field` class attribute (no slot for Python class attributes yet)"
            );
            duration_dict.insert("s".to_string(), stage_id);
            // Python: `duration_dict['d'] = self.env.cr.now()`
            duration_dict.insert("d".to_string(), Value::from(recs.env().cr().now().await?));
            record.set("duration_tracking", Value::Object(duration_dict)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_is_rotting_feature_enabled(self)` (mail_tracking_duration_mixin.py:60):
    /// to enable the rotting behavior, the following must be present:
    ///
    /// * Stage-like model (linked by '_track_duration_field') must have a
    ///   'rotting_threshold_days' integer field modeling the number of days
    ///   before a record rots
    /// * Model inheriting from duration mixin must have a
    ///   'date_last_stage_update' field tracking the last stage change
    ///
    /// Also consider overriding _get_rotting_depends_fields() and
    /// _get_rotting_domain().
    ///
    /// Certain views have access to widgets to display rotting status:
    /// 'rotting' for kanbans, 'rotting_statusbar_duration' for forms,
    /// 'rotting' for lists.
    ///
    /// :return: bool: whether the rotting feature has been configured for
    ///     this model
    //
    // TODO(port): the whole condition reads `self[self._track_duration_field]`,
    // whose name is the `_track_duration_field` class attribute of the child
    // model — no slot for Python class attributes yet.
    pub async fn _is_rotting_feature_enabled(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        todo!(
            "TODO(port): mail_tracking_duration_mixin.py:77 reads the `_track_duration_field` class attribute (no slot for Python class attributes yet)"
        )
    }
}

method! {
    /// `_get_rotting_depends_fields(self)` (mail_tracking_duration_mixin.py:82):
    /// fields added to this method through override should likely also be
    /// returned by _get_rotting_domain() override.
    ///
    /// :return: the array of fields that can affect the ability of a resource
    ///     to rot
    //
    // TODO(port): the condition reads `self._track_duration_field`.
    pub async fn _get_rotting_depends_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        todo!(
            "TODO(port): mail_tracking_duration_mixin.py:88 reads the `_track_duration_field` class attribute (no slot for Python class attributes yet)"
        )
    }
}

method! {
    /// `_get_rotting_domain(self)` (mail_tracking_duration_mixin.py:92):
    /// fields added to this method through override should likely also be
    /// returned by _get_rotting_depends_fields() override.
    ///
    /// :return: domain: conditions that must be met so that the field can be
    ///     considered rotting
    //
    // TODO(port): the domain path reads `self._track_duration_field`.
    pub async fn _get_rotting_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        todo!(
            "TODO(port): mail_tracking_duration_mixin.py:98 reads the `_track_duration_field` class attribute (no slot for Python class attributes yet)"
        )
    }
}

method! {
    /// `_compute_rotting(self)` (mail_tracking_duration_mixin.py:101):
    /// a resource is rotting if its stage has not been updated in a number of
    /// days depending on its stage's rotting_threshold_days value, assuming it
    /// matches _get_rotting_domain() conditions.
    ///
    /// If the rotting_threshold_days field is not defined on the tracked
    /// module, or if the value of rotting_threshold_days is 0, then the
    /// resource will never rot.
    // The ported code after the `_track_duration_field` todo stays visible for
    // the integrator.
    #[allow(unreachable_code, unused_variables, unused_mut)]
    pub async fn _compute_rotting(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if not self._is_rotting_feature_enabled():`
        let feature_enabled = ret_value(
            recs.call("_is_rotting_feature_enabled", &[], &Object::new()).await?,
            "_is_rotting_feature_enabled",
        )?
        .is_truthy();
        if !feature_enabled {
            recs.set("is_rotting", Value::Bool(false)).await?;
            recs.set("rotting_days", Value::Int(0)).await?;
            return Ok(Ret::None);
        }
        let now = recs.env().cr().now().await?;
        // Python: `rot_enabled = self.filtered_domain(self._get_rotting_domain())`
        let rotting_domain_value = ret_value(
            recs.call("_get_rotting_domain", &[], &Object::new()).await?,
            "_get_rotting_domain",
        )?;
        let rot_enabled = recs.filtered_domain(&Domain::new(&rotting_domain_value)?).await?;
        let mut others = recs.difference(&rot_enabled)?;
        // Python: `for stage, records in
        //          rot_enabled.grouped(self._track_duration_field).items():`
        // — the group key is the stage recordset in Python; the port groups by
        // the field value (the stage id) and browses the stage on the comodel
        let track_duration_field: String = todo!(
            "TODO(port): mail_tracking_duration_mixin.py:117 reads the `_track_duration_field` class attribute (no slot for Python class attributes yet)"
        );
        let stage_comodel = recs
            .class()
            .get_field(&track_duration_field)?
            .comodel()
            .ok_or_else(|| OdooError::internal(format!("field {track_duration_field} has no comodel")))?
            .to_string();
        for (_key, (stage_value, records)) in rot_enabled.grouped_field(&track_duration_field).await? {
            let stage = recs.model(&stage_comodel).browse(ids_of_value(&stage_value));
            // Python: `stage.rotting_threshold_days` — False on an empty stage
            let threshold = if stage.is_empty() {
                Value::Bool(false)
            } else {
                stage.get("rotting_threshold_days").await?
            };
            let threshold = TimeDelta::try_days(threshold.as_i64().unwrap_or(0)).expect("a valid day count");
            // Python: `rotting = records.filtered(lambda record:
            //          (record.date_last_stage_update or record.create_date or
            //           fields.Datetime.now()) + timedelta(days=stage.rotting_threshold_days) < now)`
            let rotting = records
                .filtered(|record| {
                    Box::pin(async move {
                        let last_update = record.get("date_last_stage_update").await?;
                        let last_update = if last_update.is_truthy() {
                            last_update
                        } else {
                            let create_date = record.get("create_date").await?;
                            if create_date.is_truthy() {
                                create_date
                            } else {
                                Value::from(odoo_orm::fields_temporal::datetime_now())
                            }
                        };
                        let last_update = last_update.as_datetime().ok_or_else(|| {
                            OdooError::internal(format!("expected a datetime, got {last_update}"))
                        })?;
                        Ok(last_update + threshold < now)
                    })
                })
                .await?;
            for record in rotting.iter() {
                record.set("is_rotting", Value::Bool(true)).await?;
                // Python: `record.rotting_days = (now - (record.date_last_stage_update
                //          or record.create_date)).days`
                let last_update = record.get("date_last_stage_update").await?;
                let last_update = if last_update.is_truthy() {
                    last_update
                } else {
                    record.get("create_date").await?
                };
                let last_update = last_update
                    .as_datetime()
                    .ok_or_else(|| OdooError::internal(format!("expected a datetime, got {last_update}")))?;
                record.set("rotting_days", Value::Int((now - last_update).num_days())).await?;
            }
            // Python: `others += records - rotting`
            others = others.concat_one(&records.difference(&rotting)?)?;
        }
        others.set("is_rotting", Value::Bool(false)).await?;
        others.set("rotting_days", Value::Int(0)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_search_is_rotting(self, operator, value)` (mail_tracking_duration_mixin.py:129).
    // The ported code after the `_track_duration_field` todo stays visible for
    // the integrator.
    #[allow(unreachable_code)]
    pub async fn _search_is_rotting(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let _value: Value = p.get("value", Value::Null)?;
        p.done()?;
        // Python: `if operator not in ['in', 'not in']: raise ValueError(...)`
        if operator != "in" && operator != "not in" {
            return Err(OdooError::internal(
                "For performance reasons, use \"=\" operators on rotting fields.",
            ));
        }
        // Python: `if not self._is_rotting_feature_enabled(): raise UserError(...)`
        let feature_enabled = ret_value(
            recs.call("_is_rotting_feature_enabled", &[], &Object::new()).await?,
            "_is_rotting_feature_enabled",
        )?
        .is_truthy();
        if !feature_enabled {
            return Err(OdooError::user("Model configuration does not support the rotting feature"));
        }
        // Python: `model_depends = [fname for fname in
        //          self._get_rotting_depends_fields() if '.' not in fname]`
        let depends_fields = ret_value(
            recs.call("_get_rotting_depends_fields", &[], &Object::new()).await?,
            "_get_rotting_depends_fields",
        )?;
        let model_depends: Vec<&str> = depends_fields
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(|name| name.as_str())
            .filter(|name| !name.contains('.'))
            .collect();
        // Python: `self.flush_model(model_depends)` — flush fields to make
        // sure DB is up to date
        recs.flush_model(Some(&model_depends)).await?;
        // Python: `self[self._track_duration_field]._name` — the stage model
        let track_duration_field: String = todo!(
            "TODO(port): mail_tracking_duration_mixin.py:136 reads the `_track_duration_field` class attribute (no slot for Python class attributes yet)"
        );
        let stage_comodel = recs
            .class()
            .get_field(&track_duration_field)?
            .comodel()
            .ok_or_else(|| OdooError::internal(format!("field {track_duration_field} has no comodel")))?
            .to_string();
        recs.model(&stage_comodel).flush_model(Some(&["rotting_threshold_days"])).await?;
        // Python: `base_query = self._search(self._get_rotting_domain())`
        let rotting_domain_value = ret_value(
            recs.call("_get_rotting_domain", &[], &Object::new()).await?,
            "_get_rotting_domain",
        )?;
        let base_query = recs._search(&Domain::new(&rotting_domain_value)?, 0, None, None, true, false).await?;

        // Our query needs to JOIN the stage field's table. This JOIN needs to
        // use the same alias as the base query to avoid non-matching alias
        // issues. Note that query objects do not make their alias table
        // available trivially, but the alias can be inferred by consulting the
        // _joins attribute and compare it to the result of make_alias()
        let table = recs.class().table();
        let stage_table_alias_name = Query::make_alias(&table, &track_duration_field);

        // We only need to add a JOIN if the stage table is not already present
        // in the query's _joins attribute.
        // Python: `if not base_query._joins or not stage_table_alias_name in base_query._joins:`
        // — a query always keeps its main table, so checking the alias is
        // enough
        let mut from_add_join = SQL::new("")?;
        if !base_query.has_join(&stage_table_alias_name) {
            let stage_table = recs.class().get_field(&track_duration_field)?.comodel().and_then(|comodel| {
                recs.env()
                    .try_model(comodel)
                    .ok()
                    .map(|stage_model| stage_model.class().table())
            });
            let stage_table = stage_table
                .ok_or_else(|| OdooError::internal(format!("unknown stage model of {track_duration_field}")))?;
            from_add_join = SQL::format(
                "
                INNER JOIN %s AS %s
                    ON %s.id = %s.%s
                ",
                [
                    SqlArg::Sql(SQL::identifier(&stage_table)?),
                    SqlArg::Sql(SQL::identifier(&stage_table_alias_name)?),
                    SqlArg::Sql(SQL::identifier(&stage_table_alias_name)?),
                    SqlArg::Sql(SQL::identifier(&table)?),
                    SqlArg::Sql(SQL::identifier(&track_duration_field)?),
                ],
            )?;
        }

        // Items with a date_last_stage_update inferior to that number of
        // months will not be returned by the search function.
        // Python: `self.env['ir.config_parameter'].sudo().get_int(
        //          'crm.lead.rot.max.months') or 12`
        let months_value = ret_value(
            recs
                .model("ir.config_parameter")
                .sudo(true)
                .call("get_int", &[v!("crm.lead.rot.max.months")], &Object::new())
                .await?,
            "ir.config_parameter.get_int",
        )?;
        let max_rotting_months = if months_value.is_truthy() { months_value.as_i64().unwrap_or(0) } else { 12 };

        // We use an F-string so that the from_add_join is added with its %s
        // parameters before the query string is processed. Python passes the
        // arguments by name; the port splices them positionally in order of
        // appearance (the rendered SQL is the same).
        let today = recs.env().cr().now().await?;
        let query = SQL::format(
            "
            WITH perishables AS (
                SELECT  %s.id AS id,
                        (
                            %s.date_last_stage_update + %s.rotting_threshold_days * interval '1 day'
                        ) AS date_rot
                FROM %s
                    %s
                WHERE
                    %s.date_last_stage_update > %s - INTERVAL %s
                    AND %s
            )
            SELECT id
            FROM perishables
            WHERE %s >= date_rot

        ",
            [
                SqlArg::Sql(SQL::identifier(&table)?),
                SqlArg::Sql(SQL::identifier(&table)?),
                SqlArg::Sql(SQL::identifier(&stage_table_alias_name)?),
                SqlArg::Sql(base_query.from_clause()?),
                SqlArg::Sql(from_add_join),
                SqlArg::Sql(SQL::identifier(&table)?),
                SqlArg::Value(Value::from(today)),
                SqlArg::Value(Value::from(format!("{max_rotting_months} months"))),
                SqlArg::Sql(base_query.where_clause()?),
                SqlArg::Value(Value::from(today)),
            ],
        )?;
        let (text, params) = query.sql_tuple();
        let cr = recs.env().cr();
        cr.execute(text, &params).await?;
        let rows = cr.dictfetchall().await?;
        // Python: `return [('id', operator, [r['id'] for r in rows])]`
        let ids: Vec<Value> = rows
            .iter()
            .filter_map(|row| row.get("id").cloned())
            .collect();
        Ok(Ret::Value(v!([v!(["id", operator, Value::from_vec(ids)])])))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = MailTrackingDurationMixin;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.tracking.duration.mixin"));
        assert_eq!(
            meta.description.as_deref(),
            Some("Mixin to compute the time a record has spent in each value a many2one field can take")
        );
        assert_eq!(meta.inherit, vec!["mail.thread".to_string()]);
        assert!(meta.abstract_);
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = MailTrackingDurationMixin.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["duration_tracking", "rotting_days", "is_rotting"]);
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // duration_tracking: Json(compute, store=True)
        let duration_tracking = field("duration_tracking");
        assert_eq!(duration_tracking.ty, FieldType::Json);
        assert_eq!(duration_tracking.string.as_deref(), Some("Status time"));
        assert_eq!(
            duration_tracking.compute.as_ref().and_then(|c| c.as_name()),
            Some("_compute_duration_tracking")
        );
        assert_eq!(duration_tracking.store, Some(true));
        // rotting_days: Integer(compute='_compute_rotting')
        let rotting_days = field("rotting_days");
        assert_eq!(rotting_days.ty, FieldType::Integer);
        assert_eq!(rotting_days.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_rotting"));
        // is_rotting: Boolean(compute, search)
        let is_rotting = field("is_rotting");
        assert_eq!(is_rotting.ty, FieldType::Boolean);
        assert_eq!(is_rotting.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_rotting"));
        assert_eq!(is_rotting.search.as_ref().and_then(|s| s.as_name()), Some("_search_is_rotting"));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailTrackingDurationMixin.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_duration_tracking",
                "_is_rotting_feature_enabled",
                "_get_rotting_depends_fields",
                "_get_rotting_domain",
                "_compute_rotting",
                "_search_is_rotting",
            ]
        );
    }

    #[tokio::test]
    async fn test_search_is_rotting_rejects_other_operators() {
        use odoo_orm::environments::Environment;
        use odoo_orm::model_class::ModelClass;
        use odoo_orm::registry::Registry;
        use std::sync::Arc;

        let mut registry = Registry::init("mail_duration_mixin_test", Vec::new());
        let class = ModelClass::new("mail.tracking.duration.mixin", MailTrackingDurationMixin.meta());
        registry.set_model("mail.tracking.duration.mixin", Arc::new(class));
        let recs = Environment::null_cursor(Arc::new(registry)).model("mail.tracking.duration.mixin");

        let search = MailTrackingDurationMixin
            .methods()
            .into_iter()
            .find(|m| m.name == "_search_is_rotting")
            .unwrap()
            .func;
        let err = search(
            &recs,
            &[v!("="), v!(true)],
            &Object::new(),
            &mut odoo_orm::method::MethodCtx::new(
                Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new())),
                0,
            ),
        )
        .await
        .unwrap_err();
        assert_eq!(err.exception_type(), "RuntimeError");
    }
}
