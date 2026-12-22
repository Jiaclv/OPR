//! The mail-activity feed of the journals in
//! `odoo/addons/account/models/account_journal_dashboard.py` lines 271-335:
//! `_transform_activity_dict` and `_get_json_activity_data`
//! (unit account-mdl-account_journal_dashboard).

use std::collections::HashMap;

use odoo::prelude::*;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::sql::{CursorSqlExt, SqlArg, SQL};

use super::helpers::{call_object, get_lang, ids_param, json_dumps};

// ---------------------------------------------------------------------------
// `_transform_activity_dict` (account_journal_dashboard.py:271-281)
// ---------------------------------------------------------------------------

method! {
    /// `_transform_activity_dict(self, activity_data)`: the JSON shape of one
    /// activity row.
    pub(crate) async fn _transform_activity_dict(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let activity_data: Object = p.get("activity_data", Object::new())?;
        p.done()?;
        let row = Value::Object(activity_data);

        // odoo_format_date(self.env, activity_data['date_deadline'])
        let lang = get_lang(recs).await?;
        let formatted_date = odoo_tools::misc::format_date(
            row.get("date_deadline").unwrap_or(&Value::Bool(false)),
            &lang,
            None,
        )?;

        let mut result = Object::new();
        result.insert("id".to_string(), row.get("id").cloned().unwrap_or(Value::Bool(false)));
        result.insert("res_id".to_string(), row.get("res_id").cloned().unwrap_or(Value::Bool(false)));
        result.insert("res_model".to_string(), row.get("res_model").cloned().unwrap_or(Value::Bool(false)));
        result.insert("status".to_string(), row.get("status").cloned().unwrap_or(Value::Bool(false)));
        // 'name': activity_data['summary'] or activity_data['act_type_name']
        let summary = row.get("summary").cloned().unwrap_or(Value::Bool(false));
        result.insert(
            "name".to_string(),
            if summary.is_truthy() {
                summary
            } else {
                row.get("act_type_name").cloned().unwrap_or(Value::Bool(false))
            },
        );
        result.insert(
            "activity_category".to_string(),
            row.get("activity_category").cloned().unwrap_or(Value::Bool(false)),
        );
        result.insert("act_type_id".to_string(), row.get("act_type_id").cloned().unwrap_or(Value::Bool(false)));
        result.insert("date".to_string(), Value::from(formatted_date));
        Ok(Ret::Value(Value::Object(result)))
    }
}

// ---------------------------------------------------------------------------
// `_get_json_activity_data` (account_journal_dashboard.py:283-335)
// ---------------------------------------------------------------------------

method! {
    /// `_get_json_activity_data(self)` (the compute of
    /// ``json_activity_data``): the activities of the moves and of the
    /// journals themselves, as one JSON dict per journal.
    pub(crate) async fn _get_json_activity_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let today = date_context_today(recs, None).await?;
        let mut activities: HashMap<i64, Vec<Value>> = HashMap::new();

        // act_type_name = self.env['mail.activity.type']._field_to_sql('act_type', 'name')
        let act_type_name = recs
            .model("mail.activity.type")
            ._field_to_sql("act_type", "name", None)
            .await?;
        let ids = ids_param(recs)?;
        let company_ids = Value::from_vec(recs.env().companies().await?.int_ids()?);

        // The named parameters of the Python query become positional: today,
        // act_type_name, ids, company_ids — twice (one branch per UNION ALL).
        let sql_query = SQL::format(
            r#"
         SELECT activity.id,
                activity.res_id,
                activity.res_model,
                activity.summary,
      CASE WHEN activity.date_deadline < %s THEN 'late' ELSE 'future' END as status,
                act_type.id as act_type_id,
                %s as act_type_name,
                act_type.category as activity_category,
                activity.date_deadline,
                move.journal_id
           FROM account_move move
           JOIN mail_activity activity ON activity.res_id = move.id AND activity.res_model = 'account.move'
      LEFT JOIN mail_activity_type act_type ON activity.activity_type_id = act_type.id
          WHERE move.journal_id = ANY(%s)
            AND move.company_id = ANY(%s)
            AND activity.active = TRUE

      UNION ALL

         SELECT activity.id,
                activity.res_id,
                activity.res_model,
                activity.summary,
      CASE WHEN activity.date_deadline < %s THEN 'late' ELSE 'future' END as status,
                act_type.id as act_type_id,
                %s as act_type_name,
                act_type.category as activity_category,
                activity.date_deadline,
                journal.id as journal_id
           FROM account_journal journal
           JOIN mail_activity activity ON activity.res_id = journal.id AND activity.res_model = 'account.journal'
      LEFT JOIN mail_activity_type act_type ON activity.activity_type_id = act_type.id
          WHERE journal.id = ANY(%s)
            AND journal.company_id = ANY(%s)
            AND activity.active = TRUE
            "#,
            [
                SqlArg::Value(Value::Date(today)),
                SqlArg::Sql(act_type_name.clone()),
                SqlArg::Value(ids.clone()),
                SqlArg::Value(company_ids.clone()),
                SqlArg::Value(Value::Date(today)),
                SqlArg::Sql(act_type_name),
                SqlArg::Value(ids),
                SqlArg::Value(company_ids),
            ],
        )?;
        let cr = recs.env().cr();
        cr.execute_sql(&sql_query).await?;
        for activity_data in cr.dictfetchall().await? {
            let journal_id = activity_data.get("journal_id").and_then(Value::as_i64).unwrap_or(0);
            let transformed = call_object(
                recs,
                "_transform_activity_dict",
                &[Value::Object(activity_data)],
                &Object::new(),
            )
            .await?;
            activities
                .entry(journal_id)
                .or_default()
                .push(Value::Object(transformed));
        }

        // journal.json_activity_data = json.dumps({'activities': activities[journal.id]})
        for journal in recs.iter() {
            let journal_id = journal.id()?.as_i64().unwrap_or(0);
            let items = activities.get(&journal_id).cloned().unwrap_or_default();
            let payload = v!({"activities": Value::from_vec(items)});
            journal.set("json_activity_data", json_dumps(&payload)?).await?;
        }
        Ok(Ret::None)
    }
}
