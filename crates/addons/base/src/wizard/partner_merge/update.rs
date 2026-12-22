//! The "Update method. Core methods to merge steps" section of
//! `odoo/addons/base/wizard/base_partner_merge.py` (lines 75-358): the
//! foreign-key and reference-field rewrites that move every relation of the
//! source partners to the destination partner, plus the small `pg_constraint`
//! helpers they use.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::models_cached::CachedSpec;
use odoo_orm::prelude::*;
use odoo_tools::sql::{CursorSqlExt, SQL, SqlArg};

use super::{id_value, ret_bool, ret_value};

/// `_logger = logging.getLogger('odoo.addons.base.partner.merge')`.
macro_rules! merge_log {
    ($level:ident, $($arg:tt)*) => {
        log::$level!(target: "odoo.addons.base.partner.merge", $($arg)*)
    };
}

/// `SQL(code, **named_args)` where some named arguments are SQL terms:
/// rewrite every `%(name)s` placeholder into a positional `%s`, collect the
/// arguments in the order they appear, and compose with [`SQL::format`].
///
/// (The port's `SQL::format_named` takes plain `Value` parameters only, while
/// the Python calls of this file pass `SQL.identifier(...)` terms as named
/// arguments; the placeholder rewrite is what Python's
/// `named_to_positional_printf` does before the `%` formatting.)
pub(crate) fn sql_format_named(code: &str, args: &[(&str, SqlArg)]) -> OdooResult<SQL> {
    let mut items: Vec<SqlArg> = Vec::with_capacity(args.len());
    let mut out = String::with_capacity(code.len());
    let mut rest = code;
    while let Some(start) = rest.find("%(") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find(")s") else {
            return Err(OdooError::internal(format!("incomplete named format in SQL code: {code:?}")));
        };
        let name = &after[..end];
        let arg = args
            .iter()
            .find(|(arg_name, _)| *arg_name == name)
            .map(|(_, arg)| arg.clone())
            .ok_or_else(|| OdooError::internal(format!("missing named argument {name:?} in SQL code: {code:?}")))?;
        out.push_str("%s");
        items.push(arg);
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    SQL::format(out, items)
}

method! {
    /// `_get_fk_on(self, table)` (base_partner_merge.py:79): return a list of
    /// many2one relation with the given table.
    ///
    /// :param table : the name of the sql table to return relations
    /// :returns a list of tuple 'table name', 'column name'.
    pub async fn _get_fk_on(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table: String = p.get("table", String::new())?;
        p.done()?;
        let query = r#"
            SELECT cl1.relname as table, att1.attname as column
            FROM pg_constraint as con, pg_class as cl1, pg_class as cl2, pg_attribute as att1, pg_attribute as att2
            WHERE con.conrelid = cl1.oid
                AND con.confrelid = cl2.oid
                AND array_lower(con.conkey, 1) = 1
                AND con.conkey[1] = att1.attnum
                AND att1.attrelid = cl1.oid
                AND cl2.relname = %s
                AND cl2.relnamespace = current_schema::regnamespace
                AND att2.attname = 'id'
                AND array_lower(con.confkey, 1) = 1
                AND con.confkey[1] = att2.attnum
                AND att2.attrelid = cl2.oid
                AND con.contype = 'f'
        "#;
        let cr = recs.env().cr();
        cr.execute(query, &[v!(table)]).await?;
        let rows = cr.fetchall().await?;
        // Python: `self.env.cr.fetchall()` -- a list of (table, column) tuples
        let pairs: Vec<Value> = rows.into_iter().map(Value::Tuple).collect();
        Ok(Ret::Value(Value::from_vec(pairs)))
    }
}

method! {
    /// `_has_check_or_unique_constraint(self, table, column)`
    /// (base_partner_merge.py:103).
    pub async fn _has_check_or_unique_constraint(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table: String = p.get("table", String::new())?;
        let column: String = p.get("column", String::new())?;
        p.done()?;
        let cr = recs.env().cr();
        cr.execute(
            r#"
            SELECT 1
            FROM pg_constraint c
            JOIN pg_class r ON (c.conrelid = r.oid)
            CROSS JOIN LATERAL unnest(c.conkey) AS cattr(attnum)
            JOIN pg_attribute a ON (a.attrelid = c.conrelid AND a.attnum = cattr.attnum)
            WHERE c.contype IN ('c', 'u')
                AND r.relname = %s
                AND r.relnamespace = current_schema::regnamespace
                AND a.attname = %s
            LIMIT 1
        "#,
            &[v!(table), v!(column)],
        ).await?;
        // Python: `return bool(self.env.cr.rowcount)`
        Ok(Ret::Value(v!(cr.rowcount().await != 0)))
    }
}

method! {
    /// `_update_foreign_keys_generic(self, model, src_records, dst_record)`
    /// (base_partner_merge.py:119): update all foreign key from the
    /// src_records to dst_record for any model.
    ///
    /// :param model: model name as a string
    /// :param src_records: merge source recordset (does not include destination one)
    /// :param dst_record: record of destination
    ///
    /// ``src_records`` / ``dst_record`` are recordsets in Python; a `Value`
    /// cannot hold a recordset (contract §13), so the registered form takes
    /// the ids and browses them in ``model``.
    pub async fn _update_foreign_keys_generic(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: String = p.opt("model")?
            .ok_or_else(|| OdooError::internal("_update_foreign_keys_generic() missing 1 required positional argument: 'model'"))?;
        let src_ids: Vec<i64> = p.opt("src_records")?
            .ok_or_else(|| OdooError::internal("_update_foreign_keys_generic() missing 1 required positional argument: 'src_records'"))?;
        let dst_id: i64 = p.opt("dst_record")?
            .ok_or_else(|| OdooError::internal("_update_foreign_keys_generic() missing 1 required positional argument: 'dst_record'"))?;
        p.done()?;
        let model_recs = recs.env().try_model(&model)?;
        // Python holds the recordsets `src_records` / `dst_record`; the port
        // only needs their ids (`_src_records` / `_dst_record` browse them,
        // mirroring `Partner.browse(...)` -- a wrong id would surface in the
        // SQL the same way it does there)
        let _src_records = model_recs.browse(src_ids.clone());
        let _dst_record = model_recs.browse(vec![Id::Db(dst_id)]);

        merge_log!(debug, "_update_foreign_keys_generic for dst_record: {dst_id} for src_records: {}", Value::from_vec(src_ids.clone()));

        let table = model_recs.class().table();
        let relations = fk_on_relations(recs, &table).await?;

        let tables: HashSet<&str> = relations.iter().map(|(relation_table, _)| relation_table.as_str()).collect();
        // Python: `cached_models = {model_cls._table: self.env[model_name] for
        // model_name, model_cls in self.env.registry.items() if model_cls._table
        // in tables and model_cls._clear_cache_name}` -- `_clear_cache_name` is
        // 'stable' for the CachedModel subclasses and absent ('') for the other
        // models; `models_cached.rs` is the port's stand-in for that class
        // attribute
        let mut cached_models: HashMap<String, Arc<CachedSpec>> = HashMap::new();
        for class in recs.env().registry().models() {
            let class_table = class.table();
            if tables.contains(class_table.as_str()) {
                if let Some(spec) = odoo_orm::models_cached::cached_spec(&class.name) {
                    cached_models.insert(class_table, spec);
                }
            }
        }

        // this guarantees cache consistency
        recs.env().invalidate_all(true).await?;

        let cr = recs.env().cr();
        // Python passes `src_records.ids` (a list → ARRAY[..]) where the SQL
        // says `ANY(%s)`, and `tuple(src_records.ids)` ((a, b) for `IN %s`)
        let src_ids_array = Value::from_vec(src_ids.clone());
        let src_ids_tuple = Value::Tuple(src_ids.iter().map(|id| Value::Int(*id)).collect());
        for (table, column) in relations {
            if table.contains("base_partner_merge_") {
                // ignore two tables
                continue;
            }

            // get list of columns of current table (except the current fk column)
            let columns: Vec<String> = odoo_tools::sql::table_columns(cr, &table)
                .await?
                .keys()
                .filter(|fld| fld.as_str() != column.as_str())
                .cloned()
                .collect();

            // do the update for the current table/column in SQL
            let table_sql = SQL::identifier(&table)?;
            let column_sql = SQL::identifier(&column)?;

            let has_rows = recs
                .env()
                .execute_query(&SQL::format(
                    "SELECT FROM %s WHERE %s IN %s LIMIT 1",
                    [SqlArg::Sql(table_sql.clone()), SqlArg::Sql(column_sql.clone()), SqlArg::Value(src_ids_tuple.clone())],
                )?)
                .await?;
            if has_rows.is_empty() {
                continue; // no record
            }

            if columns.len() <= 1 {
                // unique key treated
                let value_sql = SQL::identifier(
                    columns
                        .first()
                        .ok_or_else(|| OdooError::internal("list index out of range: columns[0]"))?,
                )?;
                let sql = sql_format_named(
                    r#"
                    UPDATE %(table)s as ___tu
                    SET %(column)s = %(dst_record_id)s
                    WHERE
                        %(column)s = ANY(%(src_record_ids)s) AND
                        NOT EXISTS (
                            SELECT 1
                            FROM %(table)s as ___tw
                            WHERE
                                %(column)s = %(dst_record_id)s AND
                                ___tu.%(value)s = ___tw.%(value)s
                        )"#,
                    &[
                        ("table", SqlArg::Sql(table_sql.clone())),
                        ("column", SqlArg::Sql(column_sql.clone())),
                        ("value", SqlArg::Sql(value_sql)),
                        ("dst_record_id", SqlArg::Value(Value::Int(dst_id))),
                        ("src_record_ids", SqlArg::Value(src_ids_array.clone())),
                    ],
                )?;
                recs.env().execute_query(&sql).await?;
            } else if !ret_bool(
                recs
                    .call("_has_check_or_unique_constraint", &[v!(table.as_str()), v!(column.as_str())], &Object::new())
                    .await?,
                "_has_check_or_unique_constraint",
            )? {
                // if there is no CHECK or UNIQUE constraint, we do it without a savepoint
                let sql = sql_format_named(
                    "UPDATE %(table)s SET %(column)s = %(dst_record_id)s WHERE %(column)s = ANY(%(src_record_ids)s)",
                    &[
                        ("table", SqlArg::Sql(table_sql.clone())),
                        ("column", SqlArg::Sql(column_sql.clone())),
                        ("dst_record_id", SqlArg::Value(Value::Int(dst_id))),
                        ("src_record_ids", SqlArg::Value(src_ids_array.clone())),
                    ],
                )?;
                recs.env().execute_query(&sql).await?;
            } else {
                // Python: `with mute_logger('odoo.sql_db'), self.env.cr.savepoint():`
                let _mute = odoo_tools::misc::mute_logger(&["odoo.sql_db"]);
                let sql = sql_format_named(
                    "UPDATE %(table)s SET %(column)s = %(dst_record_id)s WHERE %(column)s = ANY(%(src_record_ids)s)",
                    &[
                        ("table", SqlArg::Sql(table_sql.clone())),
                        ("column", SqlArg::Sql(column_sql.clone())),
                        ("dst_record_id", SqlArg::Value(Value::Int(dst_id))),
                        ("src_record_ids", SqlArg::Value(src_ids_array.clone())),
                    ],
                )?;
                let result = cr
                    .in_savepoint(|_cr| {
                        let sql = sql.clone();
                        async move {
                            recs.env().execute_query(&sql).await?;
                            Ok(())
                        }
                    })
                    .await;
                match result {
                    Ok(()) => {}
                    // updating fails, most likely due to a violated unique constraint
                    // keeping record with nonexistent partner_id is useless, better delete it
                    Err(err) if matches!(err, OdooError::Sql(_)) => {
                        let sql = sql_format_named(
                            "DELETE FROM %(table)s WHERE %(column)s = ANY(%(src_record_ids)s)",
                            &[
                                ("table", SqlArg::Sql(table_sql)),
                                ("column", SqlArg::Sql(column_sql)),
                                ("src_record_ids", SqlArg::Value(src_ids_array.clone())),
                            ],
                        )?;
                        recs.env().execute_query(&sql).await?;
                    }
                    Err(err) => return Err(err),
                }
            }

            // Python: `if (cached_model := cached_models.get(table)) is not None
            // and column in cached_model._clear_cache_on_fields:`
            if let Some(spec) = cached_models.get(&table) {
                if spec.clear_cache_on_fields().iter().any(|fname| fname == &column) {
                    recs.env().transaction().invalidate_ormcache(odoo_orm::models_cached::CLEAR_CACHE_NAME);
                }
            }
        }
        Ok(Ret::None)
    }
}

/// `_get_fk_on(self, table)`, parsed: the (table, column) pairs the query
/// returned.
async fn fk_on_relations(recs: &Records, table: &str) -> OdooResult<Vec<(String, String)>> {
    let rows = ret_value(recs.call("_get_fk_on", &[v!(table)], &Object::new()).await?, "_get_fk_on")?;
    let mut relations = Vec::new();
    for row in rows.as_slice().unwrap_or_default() {
        let pair = row.as_slice().unwrap_or_default();
        if pair.len() != 2 {
            return Err(OdooError::internal("_get_fk_on did not return (table, column) pairs"));
        }
        let relation_table = pair[0].as_str().unwrap_or_default().to_string();
        let column = pair[1].as_str().unwrap_or_default().to_string();
        relations.push((relation_table, column));
    }
    Ok(relations)
}

/// The nested `update_records(model, src, field_model='model', field_id='res_id')`
/// of `_update_reference_fields_generic` (base_partner_merge.py:217).
///
/// The Python body runs inside `with mute_logger('odoo.sql_db'),
/// self.env.cr.savepoint():` followed by `except psycopg2.Error:`; the port
/// rolls the savepoint back on any error (as `cr.savepoint()` does) and only
/// swallows the SQL ones.
async fn update_records(
    recs: &Records,
    referenced_model: &str,
    dst_record: &Records,
    src: &Records,
    model: &str,
    field_model: &str,
    field_id: &str,
) -> OdooResult<()> {
    // Python: `Model = self.env[model] if model in self.env else None`
    if !recs.env().contains_model(model) {
        return Ok(());
    }
    let model_recs = recs.env().model(model);
    let domain = v!([
        v!([field_model, "=", referenced_model]),
        v!([field_id, "=", id_value(src)?]),
    ]);
    let records = model_recs.sudo(true).search(&domain, 0, None, None).await?;
    if records.is_empty() {
        return Ok(());
    }
    let records_table = records.class().table();
    let mut write_vals = Object::new();
    write_vals.insert(field_id.to_string(), id_value(dst_record)?);
    let write_args = [Value::Object(write_vals)];
    let has_constraint = ret_bool(
        recs
            .call("_has_check_or_unique_constraint", &[v!(records_table.as_str()), v!(field_id)], &Object::new())
            .await?,
        "_has_check_or_unique_constraint",
    )?;
    if !has_constraint {
        records.sudo(true).call("write", &write_args, &Object::new()).await?;
        records.env().flush_all().await?;
        return Ok(());
    }
    // Python: `with mute_logger('odoo.sql_db'), self.env.cr.savepoint():`
    let _mute = odoo_tools::misc::mute_logger(&["odoo.sql_db"]);
    let records_in_savepoint = records.clone();
    let result = recs
        .env()
        .cr()
        .in_savepoint(|_cr| {
            let write_args = write_args.clone();
            async move {
                records_in_savepoint.sudo(true).call("write", &write_args, &Object::new()).await?;
                records_in_savepoint.env().flush_all().await?;
                Ok(())
            }
        })
        .await;
    match result {
        Ok(()) => {}
        // updating fails, most likely due to a violated unique constraint
        // keeping record with nonexistent partner_id is useless, better delete it
        Err(err) if matches!(err, OdooError::Sql(_)) => {
            records.sudo(true).call("unlink", &[], &Object::new()).await?;
        }
        Err(err) => return Err(err),
    }
    Ok(())
}

method! {
    /// `_update_reference_fields_generic(self, referenced_model, src_records,
    /// dst_record, additional_update_records=None)` (base_partner_merge.py:208):
    /// update all reference fields from the src_records to dst_record for any
    /// model.
    ///
    /// :param referenced_model: model name as a string
    /// :param src_records: merge source recordset (does not include destination one)
    /// :param dst_record: record of destination
    /// :param additional_update_records: list of tuples (model, field_model, field_id)
    ///
    /// ``src_records`` / ``dst_record`` are recordsets in Python; the
    /// registered form takes the ids and browses them in
    /// ``referenced_model``.
    pub async fn _update_reference_fields_generic(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let referenced_model: String = p.opt("referenced_model")?
            .ok_or_else(|| OdooError::internal("_update_reference_fields_generic() missing 1 required positional argument: 'referenced_model'"))?;
        let src_ids: Vec<i64> = p.opt("src_records")?
            .ok_or_else(|| OdooError::internal("_update_reference_fields_generic() missing 1 required positional argument: 'src_records'"))?;
        let dst_id: i64 = p.opt("dst_record")?
            .ok_or_else(|| OdooError::internal("_update_reference_fields_generic() missing 1 required positional argument: 'dst_record'"))?;
        let additional_update_records: Option<Vec<Value>> = p.opt("additional_update_records")?;
        p.done()?;
        let referenced_recs = recs.env().try_model(&referenced_model)?;
        let src_records = referenced_recs.browse(src_ids.clone());
        let dst_record = referenced_recs.browse(vec![Id::Db(dst_id)]);

        merge_log!(debug, "_update_reference_fields_generic for dst_record: {dst_id} for src_records: {}", Value::from_vec(src_ids.clone()));

        for record in src_records.iter() {
            update_records(recs, &referenced_model, &dst_record, &record, "ir.attachment", "res_model", "res_id").await?;
            update_records(recs, &referenced_model, &dst_record, &record, "mail.followers", "res_model", "res_id").await?;
            update_records(recs, &referenced_model, &dst_record, &record, "mail.activity", "res_model", "res_id").await?;
            update_records(recs, &referenced_model, &dst_record, &record, "mail.message", "model", "res_id").await?;
            update_records(recs, &referenced_model, &dst_record, &record, "ir.model.data", "model", "res_id").await?;
        }

        // Python: `for update_record in additional_update_records:
        // update_records(update_record['model'], src=record, ...)` -- ``record``
        // is the leftover loop variable of the previous ``for record in
        // src_records:`` loop, so the Python source actually passes the *last*
        // source record; the port reproduces that.
        let additional_update_records = additional_update_records.unwrap_or_default();
        let last_src_record = src_records.iter().last();
        for update_record in &additional_update_records {
            let Some(model) = update_record.get("model").and_then(Value::as_str) else {
                return Err(OdooError::internal("KeyError: 'model'"));
            };
            let Some(field_model) = update_record.get("field_model").and_then(Value::as_str) else {
                return Err(OdooError::internal("KeyError: 'field_model'"));
            };
            let Some(src_record) = &last_src_record else {
                return Err(OdooError::internal(
                    "UnboundLocalError: local variable 'record' referenced before assignment",
                ));
            };
            update_records(recs, &referenced_model, &dst_record, src_record, model, field_model, "res_id").await?;
        }

        let ir_model_fields = recs
            .env()
            .model("ir.model.fields")
            .sudo(true)
            .search(&v!([v!(["ttype", "=", "reference"]), v!(["store", "=", true])]), 0, None, None)
            .await?;
        for record in ir_model_fields.iter() {
            let record_model = record.get("model").await?.to_string();
            let record_name = record.get("name").await?.to_string();
            // Python: `try: Model = self.env[record.model]; field =
            // Model._fields[record.name] except KeyError: # unknown model or
            // field => skip`
            if !recs.env().contains_model(&record_model) {
                continue;
            }
            let model_recs = recs.env().model(&record_model);
            let Some(field) = model_recs.class().field(&record_name) else {
                continue;
            };

            if model_recs.class().is_abstract() || field.compute.is_some() {
                continue;
            }

            for src_record in src_records.iter() {
                // Python: `'%s,%d' % (referenced_model, src_record.id)`
                let src_id = src_record
                    .id()?
                    .as_i64()
                    .ok_or_else(|| OdooError::internal(format!("{src_record} has no database id")))?;
                let src_reference = format!("{referenced_model},{src_id}");
                let domain = v!([v!([field.name.as_str(), "=", src_reference])]);
                let records_ref = model_recs.sudo(true).search(&domain, 0, None, None).await?;
                let mut values = Object::new();
                values.insert(field.name.clone(), v!(format!("{referenced_model},{dst_id}")));
                records_ref.sudo(true).call("write", &[Value::Object(values)], &Object::new()).await?;
            }
        }

        // company_dependent fields referring the merged records
        let src_ids_tuple = Value::Tuple(src_ids.iter().map(|id| Value::Int(*id)).collect());
        let company_dependents = recs
            .env()
            .registry()
            .many2one_company_dependents
            .get(&referenced_model)
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("KeyError: {referenced_model:?}")))?;
        for (field_model, field_name) in &company_dependents {
            let field_table = recs.env().try_model(field_model)?.class().table();
            let sql = sql_format_named(
                r#"
                UPDATE %(table)s
                SET %(field)s = (
                    SELECT jsonb_object_agg(key,
                        CASE
                            WHEN value::int IN %(src_record_ids)s
                            THEN %(dest_record_id)s
                            ELSE value::int
                        END
                    )
                    FROM jsonb_each_text(%(field)s)
                )
                WHERE %(field)s IS NOT NULL
                "#,
                &[
                    ("table", SqlArg::Sql(SQL::identifier(&field_table)?)),
                    ("field", SqlArg::Sql(SQL::identifier(field_name)?)),
                    ("src_record_ids", SqlArg::Value(src_ids_tuple.clone())),
                    ("dest_record_id", SqlArg::Value(Value::Int(dst_id))),
                ],
            )?;
            recs.env().cr().execute_sql(&sql).await?;
        }

        // merge the fallback values for company dependent many2one fields
        let sql = sql_format_named(
            r#"
            UPDATE ir_default
            SET json_value =
                CASE
                    WHEN json_value::int IN %(src_record_ids)s
                    THEN %(dest_record_id)s
                    ELSE json_value
                END
            FROM ir_model_fields f
            WHERE f.id = ir_default.field_id
            AND f.company_dependent
            AND f.relation = %(model_name)s
            AND f.ttype = 'many2one'
            AND json_value ~ '^[0-9]+$';
            "#,
            &[
                ("src_record_ids", SqlArg::Value(src_ids_tuple.clone())),
                ("dest_record_id", SqlArg::Value(v!(dst_id.to_string()))),
                ("model_name", SqlArg::Value(v!(referenced_model.as_str()))),
            ],
        )?;
        recs.env().cr().execute_sql(&sql).await?;

        recs.env().flush_all().await?;

        // company_dependent fields of merged records
        let dst_table = dst_record.class().table();
        for (fname, field) in dst_record.class().fields.iter() {
            if !field.company_dependent {
                continue;
            }
            let sql = sql_format_named(
                r#"
                WITH source AS (
                    SELECT %(field)s
                    FROM  %(table)s
                    WHERE id IN %(source_ids)s
                    ORDER BY id
                ), source_agg AS (
                    SELECT jsonb_object_agg(key, value) AS value
                    FROM  source, jsonb_each(%(field)s)
                )
                UPDATE %(table)s
                SET %(field)s = source_agg.value || COALESCE(%(table)s.%(field)s, '{}'::jsonb)
                FROM source_agg
                WHERE id = %(destination_id)s AND source_agg.value IS NOT NULL
                "#,
                &[
                    ("table", SqlArg::Sql(SQL::identifier(&dst_table)?)),
                    ("field", SqlArg::Sql(SQL::identifier(fname)?)),
                    ("destination_id", SqlArg::Value(Value::Int(dst_id))),
                    ("source_ids", SqlArg::Value(src_ids_tuple.clone())),
                ],
            )?;
            recs.env().execute_query(&sql).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_update_foreign_keys(self, src_partners, dst_partner)`
    /// (base_partner_merge.py:344): update all foreign key from the
    /// src_partner to dst_partner. All many2one fields will be updated.
    ///
    /// :param src_partners : merge source res.partner recordset (does not include destination one)
    /// :param dst_partner : record of destination res.partner
    pub async fn _update_foreign_keys(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let src_ids: Vec<i64> = p.opt("src_partners")?
            .ok_or_else(|| OdooError::internal("_update_foreign_keys() missing 1 required positional argument: 'src_partners'"))?;
        let dst_id: i64 = p.opt("dst_partner")?
            .ok_or_else(|| OdooError::internal("_update_foreign_keys() missing 1 required positional argument: 'dst_partner'"))?;
        p.done()?;
        recs
            .call("_update_foreign_keys_generic", &[v!("res.partner"), Value::from_vec(src_ids), Value::Int(dst_id)], &Object::new())
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_update_reference_fields(self, src_partners, dst_partner)`
    /// (base_partner_merge.py:352): update all reference fields from the
    /// src_partner to dst_partner.
    ///
    /// :param src_partners : merge source res.partner recordset (does not include destination one)
    /// :param dst_partner : record of destination res.partner
    pub async fn _update_reference_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let src_ids: Vec<i64> = p.opt("src_partners")?
            .ok_or_else(|| OdooError::internal("_update_reference_fields() missing 1 required positional argument: 'src_partners'"))?;
        let dst_id: i64 = p.opt("dst_partner")?
            .ok_or_else(|| OdooError::internal("_update_reference_fields() missing 1 required positional argument: 'dst_partner'"))?;
        p.done()?;
        // Python: `additional_update_records = [{'model': 'calendar',
        // 'field_model': 'model_id.model'}]`
        let additional_update_records = v!([v!({"model": "calendar", "field_model": "model_id.model"})]);
        recs
            .call(
                "_update_reference_fields_generic",
                &[v!("res.partner"), Value::from_vec(src_ids), Value::Int(dst_id), additional_update_records],
                &Object::new(),
            )
            .await?;
        Ok(Ret::None)
    }
}
