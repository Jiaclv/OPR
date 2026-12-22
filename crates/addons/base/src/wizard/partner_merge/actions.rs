//! The "Actions" section of `odoo/addons/base/wizard/base_partner_merge.py`
//! (lines 39-50, 616-819): `default_get` and the wizard buttons --
//! `action_skip`, `_action_next_screen`, `_process_query`,
//! `action_start_manual_process`, `action_start_automatic_process`,
//! `parent_migration_process_cb`, `action_update_all_process` and
//! `action_merge`.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::sql::SQL;

use super::{command_set, ret_bool, ret_object, ret_records, ret_value};

/// `_logger = logging.getLogger('odoo.addons.base.partner.merge')`.
macro_rules! merge_log {
    ($level:ident, $($arg:tt)*) => {
        log::$level!(target: "odoo.addons.base.partner.merge", $($arg)*)
    };
}

/// `ast.literal_eval(...)` (Python): evaluate a literal expression -- the
/// stringified list of ids stored in the `aggr_ids` char field.
pub(crate) fn literal_eval(value: &Value) -> OdooResult<Value> {
    odoo_tools::safe_eval::expr_eval(&value.to_string(), None)
}

/// The `ir.actions.act_window` dict opening the wizard on itself, without the
/// `'views'` key (the shape `action_start_automatic_process`,
/// `parent_migration_process_cb` and `action_merge` return).
fn act_window_action(recs: &Records) -> OdooResult<Value> {
    Ok(v!({
        "type": "ir.actions.act_window",
        "res_model": recs.model_name(),
        "res_id": recs.id()?.to_value(),
        "view_mode": "form",
        "target": "new",
    }))
}

method! {
    /// `default_get(self, fields)` (base_partner_merge.py:40).
    pub async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.opt("fields")?
            .ok_or_else(|| OdooError::internal("default_get() missing 1 required positional argument: 'fields'"))?;
        p.done()?;
        let mut res = ret_object(cx.call_super(recs, args, kwargs).await?, "default_get")?;
        // active_ids = self.env.context.get('active_ids')
        let active_ids = recs.env().context().get("active_ids").cloned().unwrap_or(Value::Null);
        // Python: `if self.env.context.get('active_model') == 'res.partner' and active_ids:`
        let active_model_is_partner =
            recs.env().context().get("active_model").and_then(Value::as_str) == Some("res.partner") && active_ids.is_truthy();
        if active_model_is_partner {
            // Python: `if 'state' in fields:`
            if fields.iter().any(|name| name == "state") {
                res.insert("state".to_string(), v!("selection"));
            }
            // Python: `if 'partner_ids' in fields:`
            if fields.iter().any(|name| name == "partner_ids") {
                let ids = active_ids.to_ids().unwrap_or_default();
                res.insert("partner_ids".to_string(), Value::from_vec(vec![command_set(ids)]));
            }
            // Python: `if 'dst_partner_id' in fields:`
            if fields.iter().any(|name| name == "dst_partner_id") {
                let ordered = ret_records(
                    recs.call("_get_ordered_partner", &[active_ids.clone()], &Object::new()).await?,
                    "_get_ordered_partner",
                )?;
                res.insert("dst_partner_id".to_string(), ordered.at(-1)?.id()?.to_value());
            }
        }
        Ok(Ret::Value(Value::Object(res)))
    }
}

method! {
    /// `action_skip(self)` (base_partner_merge.py:620): skip this wizard line.
    /// Don't compute any thing, and simply redirect to the new step.
    pub async fn action_skip(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let current_line = recs.recs("current_line_id").await?;
        if !current_line.is_empty() {
            current_line.call("unlink", &[], &Object::new()).await?;
        }
        recs.call("_action_next_screen", &[], &Object::new()).await
    }
}

method! {
    /// `_action_next_screen(self)` (base_partner_merge.py:626): return the
    /// action of the next screen ; this means the wizard is set to treat the
    /// next wizard line. Each line is a subset of partner that can be merged
    /// together. If no line left, the end screen will be displayed (but an
    /// action is still returned).
    pub async fn _action_next_screen(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.env().invalidate_all(true).await?; // FIXME: is this still necessary?
        let mut values = Object::new();
        let line_ids = recs.recs("line_ids").await?;
        if !line_ids.is_empty() {
            // in this case, we try to find the next record.
            let current_line = line_ids.at(0)?;
            let aggr_ids = current_line.get("aggr_ids").await?;
            let current_partner_ids = literal_eval(&aggr_ids)?.to_ids().unwrap_or_default();
            let ordered = ret_records(
                recs.call("_get_ordered_partner", &[Value::from_vec(current_partner_ids.clone())], &Object::new()).await?,
                "_get_ordered_partner",
            )?;
            values.insert("current_line_id".to_string(), current_line.id()?.to_value());
            values.insert("partner_ids".to_string(), Value::from_vec(vec![command_set(current_partner_ids)]));
            values.insert("dst_partner_id".to_string(), ordered.at(-1)?.id()?.to_value());
            values.insert("state".to_string(), v!("selection"));
        } else {
            values.insert("current_line_id".to_string(), v!(false));
            values.insert("partner_ids".to_string(), v!([]));
            values.insert("state".to_string(), v!("finished"));
        }

        recs.call("write", &[Value::Object(values)], &Object::new()).await?;

        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "res_model": recs.model_name(),
            "res_id": recs.id()?.to_value(),
            "views": v!([v!([false, "form"])]),
            "view_mode": "form",
            "target": "new",
        })))
    }
}

method! {
    /// `_process_query(self, query)` (base_partner_merge.py:661): execute the
    /// select request and write the result in this wizard.
    ///
    /// :param query : the SQL query used to fill the wizard line
    ///
    /// Python takes a `SQL` object; the registered form takes the rendered SQL
    /// text (see `_generate_query` and the status file).
    pub async fn _process_query(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let query: String = p.opt("query")?
            .ok_or_else(|| OdooError::internal("_process_query() missing 1 required positional argument: 'query'"))?;
        p.done()?;
        recs.ensure_one()?;
        let model_mapping = ret_object(recs.call("_compute_models", &[], &Object::new()).await?, "_compute_models")?;

        // group partner query
        let rows = recs.env().execute_query(&SQL::new(query)?).await?;

        let mut counter = 0i64;
        for row in &rows {
            let min_id = row.first().cloned().unwrap_or(Value::Null);
            let aggr_ids = row.get(1).cloned().unwrap_or(Value::Null);
            // To ensure that the used partners are accessible by the user
            let partners = recs
                .env()
                .model("res.partner")
                .search(&v!([v!(["id", "in", aggr_ids])]), 0, None, None)
                .await?;
            if partners.len() < 2 {
                continue;
            }

            // exclude partner according to options
            if !model_mapping.is_empty() {
                let use_in = ret_bool(
                    recs
                        .call("_partner_use_in", &[Value::from_vec(partners.int_ids()?), Value::Object(model_mapping.clone())], &Object::new())
                        .await?,
                    "_partner_use_in",
                )?;
                if use_in {
                    continue;
                }
            }

            let mut vals = Object::new();
            vals.insert("wizard_id".to_string(), recs.id()?.to_value());
            vals.insert("min_id".to_string(), min_id);
            // Python: `'aggr_ids': partners.ids` -- the char field stores the
            // stringified list, `_action_next_screen` parses it back
            vals.insert("aggr_ids".to_string(), Value::from_vec(partners.int_ids()?));
            recs.model("base.partner.merge.line").call("create", &[Value::Object(vals)], &Object::new()).await?;
            counter += 1;
        }

        recs.call("write", &[Value::Object(vals! {"state": "selection", "number_group": counter})], &Object::new()).await?;

        merge_log!(info, "counter: {counter}");
        Ok(Ret::None)
    }
}

method! {
    /// `action_start_manual_process(self)` (base_partner_merge.py:696): start
    /// the process 'Merge with Manual Check'. Fill the wizard according to the
    /// group_by and exclude options, and redirect to the first step (treatment
    /// of first wizard line). After, for each subset of partner to merge, the
    /// wizard will be actualized.
    ///
    /// ```text
    /// - Compute the selected groups (with duplication)
    /// - If the user has selected the ``exclude_xxx`` fields, avoid the partners
    /// ```
    pub async fn action_start_manual_process(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let groups = ret_value(recs.call("_compute_selected_groupby", &[], &Object::new()).await?, "_compute_selected_groupby")?;
        let maximum_group = recs.get("maximum_group").await?;
        let query = ret_value(
            recs.call("_generate_query", &[groups, maximum_group], &Object::new()).await?,
            "_generate_query",
        )?;
        recs.call("_process_query", &[query], &Object::new()).await?;
        recs.call("_action_next_screen", &[], &Object::new()).await
    }
}

method! {
    /// `action_start_automatic_process(self)` (base_partner_merge.py:710):
    /// start the process 'Merge Automatically'. This will fill the wizard with
    /// the same mechanism as 'Merge with Manual Check', but instead of
    /// refreshing wizard with the current line, it will automatically process
    /// all lines by merging partner grouped according to the checked options.
    pub async fn action_start_automatic_process(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // here we don't redirect to the next screen, since it is automatic process
        recs.call("action_start_manual_process", &[], &Object::new()).await?;
        recs.env().invalidate_all(true).await?; // FIXME: is this still necessary?

        let line_ids = recs.recs("line_ids").await?;
        for line in line_ids.iter() {
            let partner_ids = literal_eval(&line.get("aggr_ids").await?)?.to_ids().unwrap_or_default();
            recs.call("_merge", &[Value::from_vec(partner_ids)], &Object::new()).await?;
            line.call("unlink", &[], &Object::new()).await?;
            // Python: `self.env.cr.commit()  # TODO JEM : explain why`
            recs.env().cr().commit().await?;
        }

        recs.call("write", &[Value::Object(vals! {"state": "finished"})], &Object::new()).await?;
        Ok(Ret::Value(act_window_action(recs)?))
    }
}

method! {
    /// `parent_migration_process_cb(self)` (base_partner_merge.py:734).
    pub async fn parent_migration_process_cb(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;

        let query = SQL::new(
            r#"
            SELECT
                min(p1.id),
                array_agg(DISTINCT p1.id)
            FROM
                res_partner as p1
            INNER join
                res_partner as p2
            ON
                p1.email = p2.email AND
                p1.name = p2.name AND
                (p1.parent_id = p2.id OR p1.id = p2.parent_id)
            WHERE
                p2.id IS NOT NULL
            GROUP BY
                p1.email,
                p1.name,
                CASE WHEN p1.parent_id = p2.id THEN p2.id
                    ELSE p1.id
                END
            HAVING COUNT(*) >= 2
            ORDER BY
                min(p1.id)
        "#,
        )?;
        // Python passes the `SQL` object; the registered `_process_query` takes
        // the rendered SQL text (see `_generate_query` and the status file)
        let (code, params) = query.sql_tuple();
        let rendered = odoo::sql_db::mogrify(&code, &params)?;
        recs.call("_process_query", &[v!(rendered)], &Object::new()).await?;

        let line_ids = recs.recs("line_ids").await?;
        for line in line_ids.iter() {
            let partner_ids = literal_eval(&line.get("aggr_ids").await?)?.to_ids().unwrap_or_default();
            recs.call("_merge", &[Value::from_vec(partner_ids)], &Object::new()).await?;
            line.call("unlink", &[], &Object::new()).await?;
            recs.env().cr().commit().await?;
        }

        recs.call("write", &[Value::Object(vals! {"state": "finished"})], &Object::new()).await?;

        recs
            .env()
            .cr()
            .execute(
                r#"
            UPDATE
                res_partner
            SET
                parent_id = NULL
            WHERE
                parent_id = id
        "#,
                &[],
            )
            .await?;

        Ok(Ret::Value(act_window_action(recs)?))
    }
}

method! {
    /// `action_update_all_process(self)` (base_partner_merge.py:789).
    pub async fn action_update_all_process(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        recs.call("parent_migration_process_cb", &[], &Object::new()).await?;

        // NOTE JEM : seems louche to create a new wizard instead of reuse the current one with updated options.
        // since it is like this from the initial commit of this wizard, I don't change it. yet ...
        let wizard = ret_records(
            recs.call(
                "create",
                &[v!({"group_by_vat": true, "group_by_email": true, "group_by_name": true})],
                &Object::new(),
            )
            .await?,
            "create",
        )?;
        wizard.call("action_start_automatic_process", &[], &Object::new()).await?;

        recs.call("_action_next_screen", &[], &Object::new()).await
    }
}

method! {
    /// `action_merge(self)` (base_partner_merge.py:800): merge Contact button.
    /// Merge the selected partners, and redirect to the end screen (since
    /// there is no other wizard line to process.
    pub async fn action_merge(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let partner_ids = recs.recs("partner_ids").await?;
        if partner_ids.is_empty() {
            recs.call("write", &[Value::Object(vals! {"state": "finished"})], &Object::new()).await?;
            return Ok(Ret::Value(act_window_action(recs)?));
        }

        recs.call("_merge", &[Value::from_vec(partner_ids.int_ids()?), recs.get("dst_partner_id").await?], &Object::new()).await?;

        let current_line = recs.recs("current_line_id").await?;
        if !current_line.is_empty() {
            current_line.call("unlink", &[], &Object::new()).await?;
        }

        recs.call("_action_next_screen", &[], &Object::new()).await
    }
}
