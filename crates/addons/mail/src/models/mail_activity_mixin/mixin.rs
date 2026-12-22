//! Port of the methods of `MailActivityMixin`
//! (`odoo/addons/mail/models/mail_activity_mixin.py` lines 41-537, unit
//! mail-mdl-mail_activity_mixin): the computes / search methods of the
//! activity fields, the `write` override, the reschedule actions and the
//! `activity_*` automation helpers.

use odoo::prelude::*;
use odoo_orm::domains::{Domain, NEGATIVE_CONDITION_OPERATORS};
use odoo_orm::fields::field_key;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::query::TableSQL;
use odoo_tools::misc::{clean_context, partition};
use odoo_tools::sql::{SqlArg, SQL};

use super::{db_id, domain_value, id_or_false, ids_of_value, ids_value_list, rec_ids_value, ret_records, ret_value};

method! {
    /// `_default_activity_type(self)` (mail_activity_mixin.py:41): define a
    /// default fallback activity type when requested xml id wasn't found.
    ///
    /// Can be overriden to specify the default activity type of a model.
    /// It is only called in in activity_schedule() for now.
    pub async fn _default_activity_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.env['mail.activity']._default_activity_type_for_model(self._name)`
        let activity_type = recs
            .model("mail.activity")
            .call("_default_activity_type_for_model", &[Value::from(recs.model_name())], &Object::new())
            .await?;
        Ok(activity_type)
    }
}

method! {
    /// `_compute_activity_plans_ids(self)` (mail_activity_mixin.py:103),
    /// `@api.depends('activity_ids')`.
    pub async fn _compute_activity_plans_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            // Python: `record.activity_plans_ids = record.activity_ids.activity_plan_id`
            let plan_ids = record
                .recs("activity_ids")
                .await?
                .mapped_recs("activity_plan_id")
                .await?;
            record.set("activity_plans_ids", rec_ids_value(&plan_ids)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_activity_plans_ids(self, operator, value)` (mail_activity_mixin.py:108):
    /// search panel/filter domains like ('=', True) or ('in', [True]) would be
    /// passed to SQL as "IN (true)" on an integer column, causing type errors.
    /// This method rewrites boolean-style queries into safe checks (e.g. has
    /// any plan / has no plan) while still passing through normal ID-based
    /// domains.
    ///
    /// * ``in [True]`` --> same as "has any plan"
    /// * ``not in [False]`` --> same as "has any plan"
    /// * ``in [False]`` --> same as "no plan"
    /// * ``not in [True]`` --> same as "no plan"
    pub async fn _search_activity_plans_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Bool(false))?;
        p.done()?;
        let _ = recs;
        let mut operator = operator;
        // Python: `isinstance(value, Iterable) and not isinstance(value, (str, bytes, bool))`
        if operator == "in" || operator == "not in" {
            let seq: Vec<Value> = match &value {
                Value::Array(_) | Value::Tuple(_) => value.as_slice().unwrap_or_default().to_vec(),
                _ => vec![value.clone()],
            };
            if let [only] = &seq[..] {
                if let Value::Bool(first) = only {
                    // Python: `'!=' if seq[0] else '='` for 'in',
                    // `'=' if seq[0] else '!='` for 'not in'
                    operator = if (operator == "in") == *first { "!=".to_string() } else { "=".to_string() };
                    let domain = Domain::condition("activity_ids.activity_plan_id", operator, Value::Bool(false));
                    return Ok(Ret::Value(domain_value(&domain)));
                }
            }
        }
        let domain = Domain::condition("activity_ids.activity_plan_id", operator, value);
        Ok(Ret::Value(domain_value(&domain)))
    }
}

method! {
    /// `_compute_activity_exception_type(self)` (mail_activity_mixin.py:135),
    /// `@api.depends('activity_ids.activity_type_id.decoration_type',
    /// 'activity_ids.activity_type_id.icon')`.
    pub async fn _compute_activity_exception_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // prefetch all activity types for all activities, this will avoid any
        // query in loops: Python `self.mapped('activity_ids.activity_type_id.decoration_type')`
        recs.mapped("activity_ids.activity_type_id.decoration_type").await?;
        for record in recs.iter() {
            let activity_type_ids = record
                .recs("activity_ids")
                .await?
                .mapped_recs("activity_type_id")
                .await?;
            // Python: `exception_activity_type_id = False` — a
            // `mail.activity.type` recordset or the falsy empty one
            let mut exception_activity_type_id = activity_type_ids.browse(());
            for activity_type_id in activity_type_ids.iter() {
                let decoration_type = activity_type_id.get("decoration_type").await?;
                if decoration_type == v!("danger") {
                    exception_activity_type_id = activity_type_id.clone();
                    break;
                }
                if decoration_type == v!("warning") {
                    exception_activity_type_id = activity_type_id.clone();
                }
            }
            // Python: `record.activity_exception_decoration = exception_activity_type_id
            //          and exception_activity_type_id.decoration_type`
            let decoration = if exception_activity_type_id.is_empty() {
                Value::Bool(false)
            } else {
                exception_activity_type_id.get("decoration_type").await?
            };
            let icon = if exception_activity_type_id.is_empty() {
                Value::Bool(false)
            } else {
                exception_activity_type_id.get("icon").await?
            };
            record.set("activity_exception_decoration", decoration).await?;
            record.set("activity_exception_icon", icon).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_activity_user_id(self)` (mail_activity_mixin.py:152),
    /// `@api.depends('activity_ids.user_id')`.
    pub async fn _compute_activity_user_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let activity_ids = record.recs("activity_ids").await?;
            // Python: `record.activity_ids[0].user_id if record.activity_ids else False`
            let activity_user_id = if activity_ids.is_empty() {
                Value::Bool(false)
            } else {
                let user = activity_ids.slice(0, Some(1)).recs("user_id").await?;
                id_or_false(&user)?
            };
            record.set("activity_user_id", activity_user_id).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_activity_exception_decoration(self, operator, operand)` (mail_activity_mixin.py:156).
    pub async fn _search_activity_exception_decoration(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let operand: Value = p.get("operand", Value::Bool(false))?;
        p.done()?;
        let _ = recs;
        // Python: `if operator in Domain.NEGATIVE_OPERATORS: return NotImplemented`
        if NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) {
            return Err(OdooError::internal("NotImplemented"));
        }
        let mut domain = Domain::condition("activity_ids.activity_type_id.decoration_type", operator.clone(), operand.clone());
        // Python: `if operator == 'in' and False in operand:  # relation may be falsy`
        if operator == "in" && contains_false(&operand) {
            domain = domain.or_(Domain::condition("activity_ids", "=", Value::Bool(false)));
        }
        Ok(Ret::Value(domain_value(&domain)))
    }
}

method! {
    /// `_compute_activity_state(self)` (mail_activity_mixin.py:165),
    /// `@api.depends('activity_ids.state')`.
    pub async fn _compute_activity_state(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let states = record.recs("activity_ids").await?.mapped("state").await?;
            let state = if states.iter().any(|s| s == &v!("overdue")) {
                v!("overdue")
            } else if states.iter().any(|s| s == &v!("today")) {
                v!("today")
            } else if states.iter().any(|s| s == &v!("planned")) {
                v!("planned")
            } else {
                Value::Bool(false)
            };
            record.set("activity_state", state).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_sql_activity_state(self, table)` (mail_activity_mixin.py:177):
    /// the SQL term computing `activity_state` in database (the `compute_sql`
    /// hook of the field; the table travels as a token).
    pub async fn _compute_sql_activity_state(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table_value: Value = p.get("table", Value::Null)?;
        p.done()?;
        let table = TableSQL::from_token(&table_value)?;
        // Python: `act_query = self.activity_ids._search(Domain('res_model', '=',
        //          self._name) & Domain('active', '=', True), bypass_access=True)`
        let domain = Domain::condition("res_model", "=", Value::from(recs.model_name()))
            .and_(Domain::condition("active", "=", Value::Bool(true)));
        let activity_records = recs.recs("activity_ids").await?;
        let act_query = activity_records._search(&domain, 0, None, None, true, true).await?;
        // Python: `act_query.add_where(SQL("res_id=%s", table.id))`
        act_query.add_where(SQL::format("res_id=%s", [SqlArg::Sql(table.id()?)])?)?;
        // Python: `activity_t = act_query.table; res_id_sql = activity_t.res_id`
        let activity_t = act_query.table();
        let res_id_sql = activity_t.get("res_id")?;
        // Python: `act_query.groupby = res_id_sql`
        act_query.set_groupby(Some(res_id_sql.clone()));
        // Python: `fields.Datetime.now().astimezone(UTC)` — the current UTC
        // instant (the naive local `now()` converted)
        let now = Value::from(chrono::Local::now().naive_utc());
        // Python: `act_sql = act_query.subselect(res_id_sql, SQL(...))`
        let act_sql = act_query.subselect(&[
            res_id_sql,
            SQL::format(
                r#"
            -- Global activity state
            MIN(
                -- Compute the state of each individual activities
                -- -1: overdue
                --  0: today
                --  1: planned
                SIGN(EXTRACT(day FROM (
                    %s - DATE_TRUNC('day', %s AT TIME ZONE COALESCE(%s, 'utc'))
                )))
            )::INT AS activity_state
            "#,
                [
                    SqlArg::Sql(activity_t.get("date_deadline")?),
                    SqlArg::Value(now),
                    SqlArg::Sql(activity_t.get("user_tz")?),
                ],
            )?,
        ])?;

        // Python: `act_alias = table._make_alias('activity_state')` — Python's
        // `_make_alias` binds no model by default (orm/query.py:348), so the
        // column reads as a plain qualified identifier.
        let act_alias = TableSQL::new(
            odoo_orm::query::_generate_table_alias(table.alias(), "activity_state"),
            None,
            table.query().clone(),
        );
        // Python: `table._query.add_join('LEFT JOIN LATERAL', act_alias, act_sql, SQL("TRUE"))`
        table.query().add_join(
            "LEFT JOIN LATERAL",
            act_alias.alias().to_string(),
            Some(odoo_orm::query::TableOrName::Sql(act_sql)),
            SQL::new("TRUE")?,
        )?;
        // Python: `col = act_alias.activity_state`
        let col = act_alias.get("activity_state")?;
        // Python: `SQL("CASE WHEN %(col)s < 0 ... END", col=col)` — named
        // arguments; the port splices the same column positionally.
        let sql = SQL::format(
            "CASE
            WHEN %s < 0 THEN 'overdue'
            WHEN %s = 0 THEN 'today'
            WHEN %s > 0 THEN 'planned'
            END",
            [SqlArg::Sql(col.clone()), SqlArg::Sql(col.clone()), SqlArg::Sql(col)],
        )?;
        let (text, params) = sql.sql_tuple();
        Ok(Ret::Value(v!([text, v!(params)])))
    }
}

method! {
    /// `_compute_activity_date_deadline(self)` (mail_activity_mixin.py:214),
    /// `@api.depends('activity_ids.date_deadline')`.
    pub async fn _compute_activity_date_deadline(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            // Python: `activities = record.activity_ids
            //          record.activity_date_deadline = activities[:1].date_deadline`
            let activities = record.recs("activity_ids").await?;
            let deadline = if activities.is_empty() {
                Value::Bool(false)
            } else {
                activities.slice(0, Some(1)).get("date_deadline").await?
            };
            record.set("activity_date_deadline", deadline).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_activity_date_deadline(self, operator, operand)` (mail_activity_mixin.py:219).
    pub async fn _search_activity_date_deadline(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let operand: Value = p.get("operand", Value::Bool(false))?;
        p.done()?;
        let _ = recs;
        // Python: `if operator in Domain.NEGATIVE_OPERATORS: return NotImplemented`
        if NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) {
            return Err(OdooError::internal("NotImplemented"));
        }
        let mut domain = Domain::condition("activity_ids.date_deadline", operator.clone(), operand.clone());
        // Python: `if operator == 'in' and False in operand:  # relation may be falsy`
        if operator == "in" && contains_false(&operand) {
            domain = domain.or_(Domain::condition("activity_ids", "=", Value::Bool(false)));
        }
        Ok(Ret::Value(domain_value(&domain)))
    }
}

method! {
    /// `_search_activity_user_id(self, operator, operand)` (mail_activity_mixin.py:227):
    /// field supports comparison with any boolean.
    pub async fn _search_activity_user_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let mut operand: Value = p.get("operand", Value::Bool(false))?;
        p.done()?;
        let _ = recs;
        // Python: `if operator in Domain.NEGATIVE_OPERATORS: return NotImplemented`
        if NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) {
            return Err(OdooError::internal("NotImplemented"));
        }
        let mut domain = Domain::false_();
        if operator == "in" {
            // Python: `bools, values = partition(lambda v: isinstance(v, bool), operand)`
            let items = operand.as_slice().unwrap_or_default().to_vec();
            let (bools, values) = partition(|v: &Value| matches!(v, Value::Bool(_)), items);
            if !bools.is_empty() {
                if bools.iter().any(|v| v.is_truthy()) {
                    domain = domain.or_(Domain::condition("activity_ids", "!=", Value::Bool(false)));
                }
                if bools.iter().any(|v| !v.is_truthy()) {
                    domain = domain.or_(Domain::condition("activity_ids", "=", Value::Bool(false)));
                }
                if values.is_empty() {
                    return Ok(Ret::Value(domain_value(&domain)));
                }
                operand = Value::from_vec(values);
            }
        }
        // Python: `return domain | Domain('activity_ids', 'any',
        //          [('active', 'in', [True, False]), ('user_id', operator, operand)])`
        let any_domain = Domain::condition(
            "activity_ids",
            "any",
            v!([
                v!(["active", "in", v!([true, false])]),
                v!(["user_id", operator, operand]),
            ]),
        );
        Ok(Ret::Value(domain_value(&domain.or_(any_domain))))
    }
}

method! {
    /// `_search_activity_type_id(self, operator, operand)` (mail_activity_mixin.py:246).
    pub async fn _search_activity_type_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let operand: Value = p.get("operand", Value::Bool(false))?;
        p.done()?;
        let _ = recs;
        // Python: `if operator in Domain.NEGATIVE_OPERATORS: return NotImplemented`
        if NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) {
            return Err(OdooError::internal("NotImplemented"));
        }
        let mut domain = Domain::condition("activity_ids.activity_type_id", operator.clone(), operand.clone());
        // Python: `if operator == 'in' and False in operand:  # relation may be falsy`
        if operator == "in" && contains_false(&operand) {
            domain = domain.or_(Domain::condition("activity_ids", "=", Value::Bool(false)));
        }
        Ok(Ret::Value(domain_value(&domain)))
    }
}

method! {
    /// `_search_activity_summary(self, operator, operand)` (mail_activity_mixin.py:255).
    pub async fn _search_activity_summary(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let operand: Value = p.get("operand", Value::Bool(false))?;
        p.done()?;
        let _ = recs;
        // Python: `if operator in Domain.NEGATIVE_OPERATORS: return NotImplemented`
        if NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) {
            return Err(OdooError::internal("NotImplemented"));
        }
        let mut domain = Domain::condition("activity_ids.summary", operator.clone(), operand.clone());
        // Python: `if operator == 'in' and False in operand:  # relation may be falsy`
        if operator == "in" && contains_false(&operand) {
            domain = domain.or_(Domain::condition("activity_ids", "=", Value::Bool(false)));
        }
        Ok(Ret::Value(domain_value(&domain)))
    }
}

method! {
    /// `_compute_my_activity_date_deadline(self)` (mail_activity_mixin.py:266),
    /// `@api.depends('activity_ids.date_deadline', 'activity_ids.user_id')
    /// @api.depends_context('uid')`.
    pub async fn _compute_my_activity_date_deadline(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let uid = recs.env().uid();
        for record in recs.iter() {
            // Python: `record.my_activity_date_deadline = next((activity.date_deadline
            //          for activity in record.activity_ids if activity.user_id.id == record.env.uid), False)`
            let mut deadline = Value::Bool(false);
            for activity in record.recs("activity_ids").await?.iter() {
                // Python: `activity.user_id.id` — `None` on a new id
                let user_id = activity.recs("user_id").await?.ids().first().and_then(Id::as_i64);
                if user_id == Some(uid) {
                    deadline = activity.get("date_deadline").await?;
                    break;
                }
            }
            record.set("my_activity_date_deadline", deadline).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_my_activity_date_deadline(self, operator, operand)` (mail_activity_mixin.py:274).
    pub async fn _search_my_activity_date_deadline(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let operand: Value = p.get("operand", Value::Bool(false))?;
        p.done()?;
        // Python: `self.env.user.id`
        let user_id = recs.env().user().id()?;
        // Python: `if operator in Domain.NEGATIVE_OPERATORS: return NotImplemented`
        if NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) {
            return Err(OdooError::internal("NotImplemented"));
        }
        let mut domain = Domain::condition(
            "activity_ids",
            "any",
            v!([
                v!(["active", "=", true]), // never overdue if "done"
                v!(["date_deadline", operator.clone(), operand.clone()]),
                v!(["res_model", "=", Value::from(recs.model_name())]),
                v!(["user_id", "=", user_id.to_value()]),
            ]),
        );
        // Python: `if operator == 'in' and False in operand:  # relation may be falsy`
        if operator == "in" && contains_false(&operand) {
            domain = domain.or_(Domain::condition("activity_ids", "=", Value::Bool(false)));
        }
        Ok(Ret::Value(domain_value(&domain)))
    }
}

method! {
    /// `write(self, vals)` (mail_activity_mixin.py:287): update activity names
    /// if any of the dependencies (and transitively those fields'
    /// dependencies) is written to. e.g. if self.display_name depends on
    /// 'sale_order_id.name, customer_name' and self.customer_name depends on
    /// 'partner_id' then writing to either `sale_order_id`, `customer_name` or
    /// `partner_id` will recompute the name of all activities. The trigger
    /// tree "root" is cached and already contains all the fields on this
    /// record which need to be recomputed so simply checking if
    /// "display_name" is one of them for each written field is sufficient and
    /// relatively cheap.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_value: Value = p.get("vals", Value::Null)?;
        p.done()?;
        let vals = Object::from_value(&vals_value)?;
        let result = cx.call_super(recs, args, kwargs).await?;
        let registry = recs.env().registry().clone();
        let display_name_key = field_key(recs.model_name(), "display_name");
        // Python: `if any(self._fields['display_name'] in
        //          self.pool.get_field_trigger_tree(self._fields[fname]).root for fname in vals)`
        let mut touches_display_name = false;
        for fname in vals.keys() {
            let tree = registry.get_field_trigger_tree(&field_key(recs.model_name(), fname))?;
            if tree.root.contains(&display_name_key) {
                touches_display_name = true;
                break;
            }
        }
        if touches_display_name {
            // Python: `activities = self.sudo().with_context(active_test=False).activity_ids`
            let activities = recs
                .sudo(true)
                .with_context(vals! {"active_test": false})
                .recs("activity_ids")
                .await?;
            let res_name_key = field_key(activities.model_name(), "res_name");
            // Python: `self.env.add_to_compute(res_name_field, activities - self.env.protected(res_name_field))`
            let protected = recs.env().protected(&res_name_key)?;
            let to_compute = activities.difference(&protected)?;
            recs.env().add_to_compute(&res_name_key, &to_compute)?;
        }
        Ok(result)
    }
}

/// The body of the four `action_reschedule_my_next_*` methods
/// (mail_activity_mixin.py:304-325): reschedule the next activity of the
/// current user with the matching `action_reschedule_*` of `mail.activity`.
async fn action_reschedule_my_next(recs: &Records, action: &str, args: &[Value]) -> OdooResult<Ret> {
    recs.ensure_one()?;
    // Python: `my_next_activity = self.activity_ids.filtered(
    //          lambda activity: activity.user_id == self.env.user)[:1]`
    let user = recs.env().user();
    let my_next_activity = recs
        .recs("activity_ids")
        .await?
        .filtered(|activity| {
            let user = user.clone();
            Box::pin(async move { Ok(activity.recs("user_id").await? == user) })
        })
        .await?
        .slice(0, Some(1));
    my_next_activity.call(action, args, &Object::new()).await?;
    Ok(Ret::None)
}

method! {
    /// `action_reschedule_my_next_today(self)` (mail_activity_mixin.py:304):
    /// reschedules next my activity to Today.
    pub async fn action_reschedule_my_next_today(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        action_reschedule_my_next(recs, "action_reschedule_today", &[]).await
    }
}

method! {
    /// `action_reschedule_my_next_tomorrow(self)` (mail_activity_mixin.py:310):
    /// reschedules next my activity to Tomorrow.
    pub async fn action_reschedule_my_next_tomorrow(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        action_reschedule_my_next(recs, "action_reschedule_tomorrow", &[]).await
    }
}

method! {
    /// `action_reschedule_my_next_nextweek(self)` (mail_activity_mixin.py:316):
    /// reschedules next my activity to Next Monday.
    pub async fn action_reschedule_my_next_nextweek(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        action_reschedule_my_next(recs, "action_reschedule_nextweek", &[]).await
    }
}

method! {
    /// `action_reschedule_my_next_customdate(self, date_deadline)` (mail_activity_mixin.py:322):
    /// reschedules next my activity to specified date.
    pub async fn action_reschedule_my_next_customdate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let date_deadline: Value = p.get("date_deadline", Value::Bool(false))?;
        p.done()?;
        action_reschedule_my_next(recs, "action_reschedule_customdate", &[date_deadline]).await
    }
}

method! {
    /// `activity_send_mail(self, template_id)` (mail_activity_mixin.py:327):
    /// automatically send an email based on the given mail.template, given
    /// its ID.
    pub async fn activity_send_mail(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template_id: Value = p.get("template_id", Value::Bool(false))?;
        p.done()?;
        // Python: `template = self.env['mail.template'].browse(template_id).exists()`
        let template = recs.model("mail.template").browse(ids_of_value(&template_id)).exists().await?;
        if template.is_empty() {
            return Ok(Ret::Value(v!(false)));
        }
        // Python: `self.message_post_with_source(template, subtype_xmlid='mail.mt_comment')`
        recs
            .call(
                "message_post_with_source",
                &[rec_ids_value(&template)?],
                &vals! {"subtype_xmlid": "mail.mt_comment"},
            )
            .await?;
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `activity_search(self, act_type_xmlids='', user_id=None,
    /// additional_domain=None, only_automated=True)` (mail_activity_mixin.py:339):
    /// search automated activities on current record set, given a list of
    /// activity types xml IDs. It is useful when dealing with specific types
    /// involved in automatic activities management.
    ///
    /// :param act_type_xmlids: list of activity types xml IDs
    /// :param user_id: if set, restrict to activities of that user_id;
    /// :param additional_domain: if set, filter on that domain;
    /// :param only_automated: if unset, search for all activities, not only automated ones;
    pub async fn activity_search(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let act_type_xmlids: Value = p.get("act_type_xmlids", v!(""))?;
        let user_id: Value = p.get("user_id", Value::Bool(false))?;
        let additional_domain: Value = p.get("additional_domain", Value::Bool(false))?;
        let only_automated: bool = p.get("only_automated", true)?;
        p.done()?;
        if recs.env().context().get("mail_activity_automation_skip").is_some_and(Value::is_truthy) {
            // Python: `return self.env['mail.activity']`
            return Ok(Ret::Records(recs.model("mail.activity")));
        }
        // Python: `Data = self.env['ir.model.data'].sudo()`
        let data = recs.model("ir.model.data").sudo(true);
        let mut activity_types_ids: Vec<Value> = Vec::new();
        for xmlid in act_type_xmlids.as_slice().unwrap_or_default() {
            // Python: `Data._xmlid_to_res_id(xmlid, raise_if_not_found=False)`
            let type_id = ret_value(
                data.call("_xmlid_to_res_id", &[xmlid.clone()], &vals! {"raise_if_not_found": false}).await?,
                "ir.model.data._xmlid_to_res_id",
            )?;
            if type_id.is_truthy() {
                activity_types_ids.push(type_id);
            }
        }
        if !activity_types_ids.iter().any(|v| v.is_truthy()) {
            // Python: `if not any(activity_types_ids): return self.env['mail.activity']`
            return Ok(Ret::Records(recs.model("mail.activity")));
        }

        // Python: `domain = Domain([('res_model', '=', self._name),
        //          ('res_id', 'in', self.ids), ('activity_type_id', 'in', activity_types_ids)])`
        let mut domain = Domain::and_all([
            Domain::condition("res_model", "=", Value::from(recs.model_name())),
            Domain::condition("res_id", "in", Value::from_vec(ids_value_list(recs)?)),
            Domain::condition("activity_type_id", "in", Value::from_vec(activity_types_ids)),
        ]);
        if only_automated {
            domain = domain.and_(Domain::condition("automated", "=", Value::Bool(true)));
        }
        if user_id.is_truthy() {
            domain = domain.and_(Domain::condition("user_id", "=", user_id.clone()));
        }
        if additional_domain.is_truthy() {
            // Python: `domain &= Domain(additional_domain)`
            domain = domain.and_(Domain::new(&additional_domain)?);
        }

        // Python: `return self.env['mail.activity'].search(domain)`
        let activities = recs
            .model("mail.activity")
            .search(&domain_value(&domain), 0, None, None)
            .await?;
        Ok(Ret::Records(activities))
    }
}

/// Python `False in operand` (the loose `==` of Python: `0 == False` too).
fn contains_false(operand: &Value) -> bool {
    operand.as_slice().is_some_and(|items| items.iter().any(|v| v.py_eq(&Value::Bool(false))))
}

method! {
    /// `_activity_schedule_create_vals(self, act_type_xmlid='', date_deadline=None,
    /// summary='', note='', activity_user_id_fname='', **act_values)` (mail_activity_mixin.py:372):
    /// return a list of create values to schedule activities on the current
    /// recordset. This method allow to provide as parameter act_type_xmlid.
    /// This is an xml_id of activity type instead of directly giving an
    /// activity_type_id. It is useful to avoid having various "env.ref" in the
    /// code and allow to let the mixin handle access rights.
    ///
    /// Note that unless specified otherwise in act_values, the activities
    /// created will have their "automated" field set to True.
    ///
    /// :param date_deadline: the day the activity must be scheduled on
    ///   the timezone of the user must be considered to set the correct deadline
    /// :param activity_user_id_fname: name of the user field on the record to use
    ///   as responsible for the activity. Can be a related field path.
    ///   Useless if 'user_id' is already provided in act_values.
    /// :returns: a list of activity create vals
    pub async fn _activity_schedule_create_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let act_type_xmlid: String = p.get("act_type_xmlid", String::new())?;
        let mut date_deadline: Value = p.get("date_deadline", Value::Bool(false))?;
        let summary: String = p.get("summary", String::new())?;
        let note: Value = p.get("note", v!(""))?;
        let activity_user_id_fname: String = p.get("activity_user_id_fname", String::new())?;
        let (_, mut act_values) = p.remaining();
        p.done()?;
        if !date_deadline.is_truthy() {
            // Python: `date_deadline = fields.Date.context_today(self)`
            date_deadline = Value::from(date_context_today(recs, None).await?);
        }
        if matches!(date_deadline, Value::Datetime(_)) {
            // Python: `_logger.warning("Scheduled deadline should be a date (got %s)", date_deadline)`
            odoo::netsvc::Logger::new("odoo.addons.mail.models.mail_activity_mixin")
                .warning(format!("Scheduled deadline should be a date (got {})", date_deadline.to_string()));
        }
        let activity_type_id = if !act_type_xmlid.is_empty() {
            // Python: `self.env['ir.model.data']._xmlid_to_res_id(act_type_xmlid, raise_if_not_found=False)`
            ret_value(
                recs
                    .model("ir.model.data")
                    .call("_xmlid_to_res_id", &[v!(act_type_xmlid.clone())], &vals! {"raise_if_not_found": false})
                    .await?,
                "ir.model.data._xmlid_to_res_id",
            )?
        } else {
            // Python: `act_values.get('activity_type_id', False)`
            act_values.get("activity_type_id").cloned().unwrap_or(Value::Bool(false))
        };
        let mut activity_type = recs.model("mail.activity.type").browse(ids_of_value(&activity_type_id));
        // Python: `invalid_model = activity_type.res_model and activity_type.res_model != self._name`
        let activity_type_res_model = if activity_type.is_empty() {
            Value::Bool(false)
        } else {
            activity_type.get("res_model").await?
        };
        let invalid_model = activity_type_res_model.is_truthy() && activity_type_res_model != v!(recs.model_name());
        if activity_type.is_empty() || invalid_model {
            if invalid_model {
                // Python: `_logger.warning('Invalid activity type model %s used on %s
                //          (tried with xml id %s)', ...)`
                odoo::netsvc::Logger::new("odoo.addons.mail.models.mail_activity_mixin").warning(format!(
                    "Invalid activity type model {} used on {} (tried with xml id {})",
                    activity_type_res_model.to_string(),
                    recs.model_name(),
                    act_type_xmlid,
                ));
            }
            // Python: `activity_type = self._default_activity_type()`
            // Python: `activity_type = self._default_activity_type()`
            activity_type = ret_records(
                recs.call("_default_activity_type", &[], &Object::new()).await?,
                &recs.model("mail.activity.type"),
                "_default_activity_type",
            )?;
            // Python: prevent `create_vals.update(act_values)` below from
            // restoring the inconsistent type
            act_values.shift_remove("activity_type_id");
        }

        // Python: `model_id = self.env['ir.model']._get(self._name).id`
        let ir_model = ret_records(
            recs.model("ir.model").call("_get", &[v!(recs.model_name())], &Object::new()).await?,
            &recs.model("ir.model"),
            "ir.model._get",
        )?;
        let model_id = db_id(&ir_model.id()?)?;
        let mut create_vals_list: Vec<Object> = Vec::with_capacity(recs.len());
        for record in recs.iter() {
            let activity_type_summary = if activity_type.is_empty() {
                Value::Bool(false)
            } else {
                activity_type.get("summary").await?
            };
            let activity_type_default_note = if activity_type.is_empty() {
                Value::Bool(false)
            } else {
                activity_type.get("default_note").await?
            };
            let mut create_vals = vals! {
                "activity_type_id": id_or_false(&activity_type)?,
                "summary": if summary.is_empty() { activity_type_summary } else { Value::from(summary.clone()) },
                "automated": true,
                "note": if note.is_truthy() { note.clone() } else { activity_type_default_note },
                "date_deadline": date_deadline.clone(),
                "res_model_id": model_id,
                "res_id": db_id(&record.id()?)?,
            };
            // Python: `create_vals.update(act_values)`
            for (key, value) in &act_values {
                create_vals.insert(key.clone(), value.clone());
            }
            if not_set(&create_vals, "user_id") && not_set(&create_vals, "role_id") && !activity_user_id_fname.is_empty() {
                // Python: `try: user = record.mapped(activity_user_id_fname)
                //         except Exception: warning`
                match record.mapped_recs(&activity_user_id_fname).await {
                    Err(_) => {
                        // Python: `_logger.warning("Unable to determine the responsible for
                        //          the activity to schedule. We were not able to fetch value
                        //          of field '%s'.", ...)`
                        odoo::netsvc::Logger::new("odoo.addons.mail.models.mail_activity_mixin").warning(format!(
                            "Unable to determine the responsible for the activity to schedule. \
                             We were not able to fetch value of field '{}'.",
                            activity_user_id_fname,
                        ));
                    }
                    Ok(user) => {
                        // Python: `if not isinstance(user, self.pool['res.users']): warning`
                        if user.model_name() != "res.users" {
                            // Python: `_logger.warning('The field "%s" must be related to
                            //          the res.users model.', ...)`
                            odoo::netsvc::Logger::new("odoo.addons.mail.models.mail_activity_mixin").warning(format!(
                                "The field \"{}\" must be related to the res.users model.",
                                activity_user_id_fname,
                            ));
                        } else if !user.is_empty() {
                            // Python: `create_vals['user_id'] = user.ids[0]`
                            create_vals.insert("user_id".to_string(), db_id(&user.ids()[0])?.into());
                        }
                    }
                }
            }
            if not_set(&create_vals, "user_id") && not_set(&create_vals, "role_id") {
                // Python: `if not create_vals.get('user_id') and not create_vals.get('role_id')
                //          and activity_type.default_user_id: create_vals['user_id'] = activity_type.default_user_id.id`
                let default_user_id = activity_type.recs("default_user_id").await?;
                if !default_user_id.is_empty() {
                    create_vals.insert("user_id".to_string(), db_id(&default_user_id.id()?)?.into());
                }
            }
            create_vals_list.push(create_vals);
        }
        Ok(Ret::Value(Value::from_vec(
            create_vals_list.into_iter().map(Value::Object).collect::<Vec<_>>(),
        )))
    }
}

/// `not create_vals.get(name)`: the key is missing or falsy.
fn not_set(vals: &Object, name: &str) -> bool {
    !vals.get(name).is_some_and(Value::is_truthy)
}

method! {
    /// `activity_schedule(self, act_type_xmlid='', date_deadline=None,
    /// summary='', note='', activity_user_id_fname='', **act_values)` (mail_activity_mixin.py:446):
    /// schedule activities on each record of the current record set (see
    /// `_activity_schedule_create_vals`).
    pub async fn activity_schedule(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let act_type_xmlid: String = p.get("act_type_xmlid", String::new())?;
        let date_deadline: Value = p.get("date_deadline", Value::Bool(false))?;
        let summary: String = p.get("summary", String::new())?;
        let note: Value = p.get("note", v!(""))?;
        let activity_user_id_fname: String = p.get("activity_user_id_fname", String::new())?;
        let (_, act_values) = p.remaining();
        p.done()?;
        if recs.env().context().get("mail_activity_automation_skip").is_some_and(Value::is_truthy) {
            return Ok(Ret::Value(v!(false)));
        }
        // Python: `create_vals_list = self._activity_schedule_create_vals(
        //          act_type_xmlid, date_deadline, summary, note, activity_user_id_fname, **act_values)`
        let mut create_kwargs = act_values.clone();
        create_kwargs.insert("act_type_xmlid".to_string(), v!(act_type_xmlid));
        create_kwargs.insert("date_deadline".to_string(), date_deadline);
        create_kwargs.insert("summary".to_string(), v!(summary));
        create_kwargs.insert("note".to_string(), note);
        create_kwargs.insert("activity_user_id_fname".to_string(), v!(activity_user_id_fname));
        let create_vals = ret_value(
            recs.call("_activity_schedule_create_vals", &[], &create_kwargs).await?,
            "_activity_schedule_create_vals",
        )?;
        let vals_list = create_vals
            .as_slice()
            .unwrap_or_default()
            .iter()
            .map(Object::from_value)
            .collect::<OdooResult<Vec<_>>>()?;
        // Python: `activities = self.env['mail.activity'].with_context(
        //          clean_context(self.env.context)).create(create_vals_list)`
        let activities = recs
            .model("mail.activity")
            .with_context(odoo_orm::records::ContextReplace(clean_context(recs.env().context())))
            .create(vals_list)
            .await?;
        // Python: `self._activity_schedule_postprocess(activities)`
        recs
            .call("_activity_schedule_postprocess", &[rec_ids_value(&activities)?], &Object::new())
            .await?;
        // Python: `return activities.with_context(self.env.context)`
        let activities = activities.with_context(recs.env().context().clone());
        Ok(Ret::Records(activities))
    }
}

method! {
    /// `_activity_schedule_postprocess(self, activities)` (mail_activity_mixin.py:456):
    /// hook called after scheduling ``activities`` on ``self``.
    pub async fn _activity_schedule_postprocess(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _activities: Value = p.get("activities", Value::Bool(false))?;
        p.done()?;
        let _ = recs;
        Ok(Ret::None)
    }
}

method! {
    /// `_activity_schedule_with_view(self, act_type_xmlid='', date_deadline=None,
    /// summary='', views_or_xmlid='', render_context=None, **act_values)` (mail_activity_mixin.py:459):
    /// helper method: schedule an activity on each record of the current
    /// record set.
    ///
    /// This method allows to the same mecanism as ``activity_schedule``, but
    /// provides 2 additionnal parameters:
    ///
    /// :param views_or_xmlid: record of ir.ui.view or string representing the xmlid
    ///     of the qweb template to render (a recordset argument travels
    ///     through the dynamic call as its ids, contract §13)
    /// :param render_context: the values required to render the given qweb template
    pub async fn _activity_schedule_with_view(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let act_type_xmlid: String = p.get("act_type_xmlid", String::new())?;
        let date_deadline: Value = p.get("date_deadline", Value::Bool(false))?;
        let summary: String = p.get("summary", String::new())?;
        let views_or_xmlid: Value = p.get("views_or_xmlid", v!(""))?;
        let render_context_value: Value = p.get("render_context", Value::Null)?;
        let (_, act_values) = p.remaining();
        p.done()?;
        if recs.env().context().get("mail_activity_automation_skip").is_some_and(Value::is_truthy) {
            return Ok(Ret::Value(v!(false)));
        }

        // Python: `view_ref = views_or_xmlid.id if isinstance(views_or_xmlid,
        //          models.BaseModel) else views_or_xmlid` — a recordset argument
        // already arrives as its ids
        let view_ref = views_or_xmlid;
        // Python: `render_context = render_context or dict()`
        let mut render_context = match render_context_value {
            Value::Object(object) => object,
            _ => Object::new(),
        };
        let mut activities = recs.model("mail.activity");
        for record in recs.iter() {
            // Python: `render_context['object'] = record`
            render_context.insert("object".to_string(), rec_ids_value(&record)?);
            // Python: `note = self.env['ir.qweb']._render(view_ref, render_context,
            //          minimal_qcontext=True, raise_if_not_found=False)`
            let note = ret_value(
                recs
                    .model("ir.qweb")
                    .call(
                        "_render",
                        &[view_ref.clone(), Value::Object(render_context.clone())],
                        &vals! {"minimal_qcontext": true, "raise_if_not_found": false},
                    )
                    .await?,
                "ir.qweb._render",
            )?;
            // Python: `activities += record.activity_schedule(
            //          act_type_xmlid=..., date_deadline=..., summary=..., note=note, **act_values)`
            let mut schedule_kwargs = act_values.clone();
            schedule_kwargs.insert("act_type_xmlid".to_string(), v!(act_type_xmlid.clone()));
            schedule_kwargs.insert("date_deadline".to_string(), date_deadline.clone());
            schedule_kwargs.insert("summary".to_string(), v!(summary.clone()));
            schedule_kwargs.insert("note".to_string(), note.clone());
            let scheduled = ret_records(
                record.call("activity_schedule", &[], &schedule_kwargs).await?,
                &recs.model("mail.activity"),
                "activity_schedule",
            )?;
            activities = activities.concat_one(&scheduled)?;
        }
        Ok(Ret::Records(activities))
    }
}

method! {
    /// `activity_reschedule(self, act_type_xmlids, user_id=None,
    /// date_deadline=None, new_user_id=None, only_automated=True)` (mail_activity_mixin.py:483):
    /// reschedule some automated activities. Activities to reschedule are
    /// selected based on type xml ids and optionally by user. Purpose is to be
    /// able to
    ///
    /// * update the deadline to date_deadline;
    /// * update the responsible to new_user_id;
    pub async fn activity_reschedule(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let act_type_xmlids: Value = p.get("act_type_xmlids", v!([]))?;
        let user_id: Value = p.get("user_id", Value::Bool(false))?;
        let date_deadline: Value = p.get("date_deadline", Value::Bool(false))?;
        let new_user_id: Value = p.get("new_user_id", Value::Bool(false))?;
        let only_automated: bool = p.get("only_automated", true)?;
        p.done()?;
        if recs.env().context().get("mail_activity_automation_skip").is_some_and(Value::is_truthy) {
            return Ok(Ret::Value(v!(false)));
        }

        // Python: `activity_types_ids = [Data._xmlid_to_res_id(xmlid, raise_if_not_found=False)
        //          for xmlid in act_type_xmlids]; activity_types_ids = [i for i in ... if i]`
        let data = recs.model("ir.model.data").sudo(true);
        let mut activity_types_ids: Vec<Value> = Vec::new();
        for xmlid in act_type_xmlids.as_slice().unwrap_or_default() {
            let act_type_id = ret_value(
                data.call("_xmlid_to_res_id", &[xmlid.clone()], &vals! {"raise_if_not_found": false}).await?,
                "ir.model.data._xmlid_to_res_id",
            )?;
            if act_type_id.is_truthy() {
                activity_types_ids.push(act_type_id);
            }
        }
        if !activity_types_ids.iter().any(|v| v.is_truthy()) {
            return Ok(Ret::Value(v!(false)));
        }
        let activities = ret_records(
            recs
                .call(
                    "activity_search",
                    &[act_type_xmlids.clone()],
                    &vals! {
                        "user_id": user_id.clone(),
                        "only_automated": only_automated,
                    },
                )
                .await?,
            &recs.model("mail.activity"),
            "activity_search",
        )?;
        if !activities.is_empty() {
            let mut write_vals = Object::new();
            if date_deadline.is_truthy() {
                write_vals.insert("date_deadline".to_string(), date_deadline);
            }
            if new_user_id.is_truthy() {
                write_vals.insert("user_id".to_string(), new_user_id);
            }
            activities.write(write_vals).await?;
        }
        Ok(Ret::Records(activities))
    }
}

method! {
    /// `activity_feedback(self, act_type_xmlids, user_id=None, feedback=None,
    /// attachment_ids=None, only_automated=True)` (mail_activity_mixin.py:509):
    /// set activities as done, limiting to some activity types and optionally
    /// to a given user.
    pub async fn activity_feedback(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let act_type_xmlids: Value = p.get("act_type_xmlids", v!([]))?;
        let user_id: Value = p.get("user_id", Value::Bool(false))?;
        let feedback: Value = p.get("feedback", Value::Bool(false))?;
        let attachment_ids: Value = p.get("attachment_ids", Value::Bool(false))?;
        let only_automated: bool = p.get("only_automated", true)?;
        p.done()?;
        if recs.env().context().get("mail_activity_automation_skip").is_some_and(Value::is_truthy) {
            return Ok(Ret::Value(v!(false)));
        }

        let data = recs.model("ir.model.data").sudo(true);
        let mut activity_types_ids: Vec<Value> = Vec::new();
        for xmlid in act_type_xmlids.as_slice().unwrap_or_default() {
            let act_type_id = ret_value(
                data.call("_xmlid_to_res_id", &[xmlid.clone()], &vals! {"raise_if_not_found": false}).await?,
                "ir.model.data._xmlid_to_res_id",
            )?;
            if act_type_id.is_truthy() {
                activity_types_ids.push(act_type_id);
            }
        }
        if !activity_types_ids.iter().any(|v| v.is_truthy()) {
            return Ok(Ret::Value(v!(false)));
        }
        let activities = ret_records(
            recs
                .call(
                    "activity_search",
                    &[act_type_xmlids.clone()],
                    &vals! {
                        "user_id": user_id.clone(),
                        "only_automated": only_automated,
                    },
                )
                .await?,
            &recs.model("mail.activity"),
            "activity_search",
        )?;
        if !activities.is_empty() {
            // Python: `activities.action_feedback(feedback=feedback, attachment_ids=attachment_ids)`
            activities
                .call(
                    "action_feedback",
                    &[],
                    &vals! {
                        "feedback": feedback,
                        "attachment_ids": attachment_ids,
                    },
                )
                .await?;
        }
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `activity_unlink(self, act_type_xmlids, user_id=None,
    /// only_automated=True)` (mail_activity_mixin.py:525): unlink activities,
    /// limiting to some activity types and optionally to a given user.
    pub async fn activity_unlink(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let act_type_xmlids: Value = p.get("act_type_xmlids", v!([]))?;
        let user_id: Value = p.get("user_id", Value::Bool(false))?;
        let only_automated: bool = p.get("only_automated", true)?;
        p.done()?;
        if recs.env().context().get("mail_activity_automation_skip").is_some_and(Value::is_truthy) {
            return Ok(Ret::Value(v!(false)));
        }

        let data = recs.model("ir.model.data").sudo(true);
        let mut activity_types_ids: Vec<Value> = Vec::new();
        for xmlid in act_type_xmlids.as_slice().unwrap_or_default() {
            let act_type_id = ret_value(
                data.call("_xmlid_to_res_id", &[xmlid.clone()], &vals! {"raise_if_not_found": false}).await?,
                "ir.model.data._xmlid_to_res_id",
            )?;
            if act_type_id.is_truthy() {
                activity_types_ids.push(act_type_id);
            }
        }
        if !activity_types_ids.iter().any(|v| v.is_truthy()) {
            return Ok(Ret::Value(v!(false)));
        }
        // Python: `self.activity_search(act_type_xmlids, user_id=user_id,
        //          only_automated=only_automated).unlink()`
        ret_records(
            recs
                .call(
                    "activity_search",
                    &[act_type_xmlids.clone()],
                    &vals! {
                        "user_id": user_id.clone(),
                        "only_automated": only_automated,
                    },
                )
                .await?,
            &recs.model("mail.activity"),
            "activity_search",
        )?
        .unlink()
        .await?;
        Ok(Ret::Value(v!(true)))
    }
}
